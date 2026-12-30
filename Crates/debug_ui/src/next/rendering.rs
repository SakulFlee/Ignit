//! New-UI rendering controls panel.
//!
//! The controls mirror the runtime resources they edit: [`RenderSettings`],
//! [`VolumetricSettings`], [`SkyClock`], and [`DebugToggleState`]. Every row is
//! built once and refreshed in place so the scroll position survives changes.

use std::any::TypeId;

use ignit_app::{CameraControlSettings, OrthographicForwardMode, RenderSettings, Scene2DBatch};
use ignit_audio::AudioDebugSettings;
use ignit_camera::ProjectionMode;
use ignit_debug_render::{BoundsMode, DebugToggleState, TransformDebugSettings};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CloudMode, CloudQuality, CloudSettings, ShadowPcf,
    ShadowSettings, SkyClock, VolumetricQuality, VolumetricSettings,
};
use ignit_physics::{PhysicsDebugSettings2D, PhysicsDebugSettings3D};
use ignit_renderer::{AntiAliasing, SmaaQuality};
use ignit_ui::{
    UiColor, UiDebugSettings, UiDimension, UiDirty, UiDocumentNode, UiEvent, UiLayout, UiStats,
    UiStyle, UiTextStats, UiTextStyle, UiTextWrap, UiWidget, UiWidgetSpec,
};

use crate::state::{DebugMessage, DebugUiState, PanelId};

pub(super) const WINDOW_ID: &str = "debug_render_window";
const LIGHT_CAMERA_OFF: &str = "Off";
const LABEL_WIDTH: f32 = 142.0;
const RADIO_LABEL_WIDTH: f32 = 112.0;
const ROW_HEIGHT: f32 = 24.0;
const RADIO_HEIGHT: f32 = 26.0;

const AA_OPTIONS: [AntiAliasing; 4] = [
    AntiAliasing::Off,
    AntiAliasing::Fxaa,
    AntiAliasing::Smaa,
    AntiAliasing::Taa,
];
const SMAA_OPTIONS: [SmaaQuality; 4] = [
    SmaaQuality::Low,
    SmaaQuality::Medium,
    SmaaQuality::High,
    SmaaQuality::Ultra,
];
const PCF_OPTIONS: [ShadowPcf; 4] = [
    ShadowPcf::One,
    ShadowPcf::Four,
    ShadowPcf::Nine,
    ShadowPcf::Sixteen,
];
const BOUNDS_OPTIONS: [BoundsMode; 4] = [
    BoundsMode::Off,
    BoundsMode::Spheres,
    BoundsMode::Boxes,
    BoundsMode::Both,
];
const QUALITY_OPTIONS: [VolumetricQuality; 4] = [
    VolumetricQuality::Low,
    VolumetricQuality::Medium,
    VolumetricQuality::High,
    VolumetricQuality::Mobile,
];
const CLOUD_QUALITY_OPTIONS: [CloudQuality; 4] = [
    CloudQuality::Low,
    CloudQuality::Medium,
    CloudQuality::High,
    CloudQuality::Mobile,
];
const GLARE_ARMS: [u32; 3] = [4, 6, 8];
const PRESET_PERCENTS: [u32; 4] = [100, 75, 50, 25];
/// The preset radio group has one extra slot for a hand-tuned slider value.
const PRESET_CUSTOM: usize = PRESET_PERCENTS.len();
const PRESET_LABELS: [&str; 5] = ["1x", "0.75x", "0.5x", "0.25x", "Custom"];

pub(super) fn build(world: &World) -> UiDocumentNode {
    let render = world
        .get_resource::<RenderSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let camera_controls = world
        .get_resource::<CameraControlSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let volumetrics = world
        .get_resource::<VolumetricSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let clouds = world
        .get_resource::<CloudSettings>()
        .map(|settings| *settings)
        .unwrap_or(CloudSettings {
            mode: CloudMode::Off,
            ..CloudSettings::default()
        });
    let projection = active_projection(world);
    let shadow_pcf = world
        .get_resource::<ShadowSettings>()
        .map(|settings| settings.pcf)
        .unwrap_or_default();
    let sky = world.get_resource::<SkyClock>().map(|clock| *clock);
    let debug = world
        .get_resource::<DebugToggleState>()
        .map(|toggle| toggle.settings);
    let physics_3d = world
        .get_resource::<PhysicsDebugSettings3D>()
        .map(|settings| *settings);
    let physics_2d = world
        .get_resource::<PhysicsDebugSettings2D>()
        .map(|settings| *settings);
    let transform_debug = world
        .get_resource::<TransformDebugSettings>()
        .map(|settings| *settings);
    let audio_debug = world
        .get_resource::<AudioDebugSettings>()
        .map(|settings| *settings);
    let ui_debug = world
        .get_resource::<UiDebugSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let ui_stats = world
        .get_resource::<UiStats>()
        .map(|stats| *stats)
        .unwrap_or_default();
    let text_stats = world
        .get_resource::<UiTextStats>()
        .map(|stats| *stats)
        .unwrap_or_default();
    let light_camera_lights = crate::light_camera::light_options(world);
    let light_camera_selected = crate::light_camera::selected_light(world)
        .and_then(|entity| {
            light_camera_lights
                .iter()
                .position(|(candidate, _)| *candidate == entity)
        })
        .map(|index| index + 1)
        .unwrap_or(0);
    let mut light_camera_options = Vec::with_capacity(light_camera_lights.len() + 1);
    light_camera_options.push(LIGHT_CAMERA_OFF.to_string());
    light_camera_options.extend(light_camera_lights.iter().map(|(_, label)| label.clone()));
    let light_camera_option_refs: Vec<&str> =
        light_camera_options.iter().map(String::as_str).collect();

    let mut content = UiDocumentNode::new("debug_render_scroll").layout(
        UiLayout::column()
            .absolute()
            .inset(ignit_ui::UiEdges {
                left: ignit_ui::UiDimension::Length(8.0),
                right: ignit_ui::UiDimension::Length(8.0),
                top: ignit_ui::UiDimension::Length(34.0),
                bottom: ignit_ui::UiDimension::Length(8.0),
            })
            .gap(4.0),
    );
    content = content.scroll();

    content = content.child(heading("Scaling"));
    content = content.child(radio_row(
        PRESET_LABELS.as_slice(),
        "debug_render_scale_presets",
        preset_index(render.render_scale),
    ));
    content = content.child(slider(
        "Render scale",
        "debug_render_scale",
        render.min_render_scale,
        render.max_render_scale,
        render.render_scale,
    ));
    content = content.child(toggle_row(
        "Adaptive scale",
        "debug_render_adaptive",
        render.adaptive_render_scale,
    ));

    content = content.child(heading("Frame pacing"));
    content = content.child(slider(
        "Target FPS",
        "debug_render_target_fps",
        15.0,
        240.0,
        render.target_fps as f32,
    ));
    content = content.child(toggle_row(
        "Frame cap",
        "debug_render_frame_cap",
        render.fps_limit.is_some(),
    ));
    content = content.child(
        slider(
            "Cap FPS",
            "debug_render_frame_cap_fps",
            15.0,
            240.0,
            render.fps_limit.unwrap_or(render.target_fps) as f32,
        )
        .style(UiStyle::default().visible(render.fps_limit.is_some())),
    );
    content = content.child(toggle_row(
        "VSync",
        "debug_render_vsync",
        render.vsync_enabled,
    ));

    content = content.child(heading("Anti-aliasing"));
    content = content.child(dropdown(
        "debug_render_aa",
        &AA_OPTIONS
            .iter()
            .map(|mode| label_aa(*mode))
            .collect::<Vec<_>>(),
        AA_OPTIONS
            .iter()
            .position(|mode| *mode == render.anti_aliasing)
            .unwrap_or(0),
    ));
    content = content.child(label_with_id("debug_render_smaa_label", "SMAA quality"));
    content = content.child(dropdown(
        "debug_render_smaa",
        &SMAA_OPTIONS
            .iter()
            .map(|quality| label_smaa(*quality))
            .collect::<Vec<_>>(),
        SMAA_OPTIONS
            .iter()
            .position(|quality| *quality == render.smaa_quality)
            .unwrap_or(2),
    ));
    content = content.child(heading("Light camera"));
    content = content.child(dropdown(
        "debug_render_light_camera",
        &light_camera_option_refs,
        light_camera_selected,
    ));
    content = content.child(note(
        "Moves the active camera to the selected light. Directional lights keep the current position and align the view.",
    ));

    content = content.child(heading("Shadows"));
    content = content.child(labelled_radio_row(
        "PCF",
        "debug_render_shadow_pcf",
        &PCF_OPTIONS
            .iter()
            .map(|pcf| pcf.label())
            .collect::<Vec<_>>(),
        PCF_OPTIONS
            .iter()
            .position(|pcf| *pcf == shadow_pcf)
            .unwrap_or(3),
    ));
    content = content.child(heading("Rendering path"));
    content = content.child(toggle_row(
        "Deferred (hybrid)",
        "debug_render_deferred",
        render.deferred_enabled,
    ));
    content = content.child(note(
        "Disable to force opaque PBR materials through forward rendering.",
    ));
    content = content.child(toggle_row(
        "Screen-space reflections",
        "debug_render_reflections",
        render.reflections_enabled,
    ));
    content = content.child(slider(
        "Reflection intensity",
        "debug_render_reflection_intensity",
        0.0,
        1.0,
        render.reflection_intensity,
    ));
    content = content.child(note(
        "Reflects geometry on polished deferred surfaces, including the optional planar mirror passes; matte surfaces keep image-based reflections.",
    ));

    content = content.child(heading("Exposure & bloom"));
    content = content.child(slider(
        "Exposure",
        "debug_render_exposure",
        0.1,
        4.0,
        render.exposure,
    ));
    content = content.child(slider(
        "Contrast",
        "debug_render_contrast",
        0.5,
        2.0,
        render.contrast,
    ));
    content = content.child(toggle_row(
        "Bloom / glare",
        "debug_render_bloom",
        render.bloom_enabled,
    ));
    content = content.child(slider(
        "Bloom threshold",
        "debug_render_bloom_threshold",
        0.0,
        8.0,
        render.bloom_threshold,
    ));
    content = content.child(slider(
        "Bloom intensity",
        "debug_render_bloom_intensity",
        0.0,
        2.0,
        render.bloom_intensity,
    ));
    content = content.child(toggle_row(
        "Light glare",
        "debug_render_light_glare",
        render.light_glare,
    ));
    let star_shape_visible = render.light_glare && render.glare_stars;
    content = content.child(
        toggle_row("Star flare", "debug_render_glare_stars", render.glare_stars)
            .style(UiStyle::default().visible(render.light_glare)),
    );
    content = content.child(
        labelled_radio_row(
            "Star arms",
            "debug_render_glare_arms",
            &["4", "6", "8"],
            GLARE_ARMS
                .iter()
                .position(|arms| *arms == render.glare_star_arms)
                .unwrap_or(2),
        )
        .style(UiStyle::default().visible(star_shape_visible)),
    );
    content = content.child(
        slider(
            "Star inner",
            "debug_render_glare_inner",
            0.0,
            0.5,
            render.glare_star_inner,
        )
        .style(UiStyle::default().visible(star_shape_visible)),
    );
    content = content.child(
        slider(
            "Star outer",
            "debug_render_glare_outer",
            0.0,
            0.5,
            render.glare_star_outer,
        )
        .style(UiStyle::default().visible(star_shape_visible)),
    );
    content = content.child(
        slider(
            "Star length",
            "debug_render_glare_length",
            1.0,
            12.0,
            render.glare_star_length,
        )
        .style(UiStyle::default().visible(star_shape_visible)),
    );

    content = content.child(toggle_row(
        "Gradient dither",
        "debug_render_dither",
        render.dither,
    ));
    content = content.child(note(
        "Adds sub-LSB noise to the tonemap so smooth sky, fog and IBL gradients do not band at 8-bit.",
    ));

    content = content.child(heading("Projection"));
    content = content.child(labelled_radio_row(
        "Mode",
        "debug_render_projection",
        &["Perspective", "Orthographic"],
        match projection {
            Some(ProjectionMode::Orthographic) => 1,
            _ => 0,
        },
    ));
    content = content.child(
        note_with_id(
            "debug_render_projection_note",
            "No active camera; projection changes apply to the next camera.",
        )
        .style(
            UiStyle::default()
                .visible(projection.is_none())
                .padding_text(note_text_style()),
        ),
    );
    content = content.child(
        labelled_radio_row(
            "Ortho W/S",
            "debug_render_ortho_forward",
            &["Dolly", "Depth"],
            match camera_controls.orthographic_forward {
                OrthographicForwardMode::Dolly => 0,
                OrthographicForwardMode::Depth => 1,
            },
        )
        .style(UiStyle::default().visible(projection == Some(ProjectionMode::Orthographic))),
    );
    content = content.child(note(
        "Dolly turns W/S into orthographic zoom; Depth keeps view-axis movement.",
    ));

    content = content.child(heading("Volumetrics"));
    content = content.child(toggle_row(
        "Enabled",
        "debug_render_volumetrics",
        volumetrics.enabled,
    ));
    content = content.child(toggle_row(
        "Temporal history",
        "debug_render_temporal",
        volumetrics.temporal_history,
    ));
    content = content.child(slider(
        "Base density",
        "debug_render_density",
        0.0,
        0.05,
        volumetrics.density,
    ));
    content = content.child(slider(
        "Base height (Y)",
        "debug_render_height_base",
        -10.0,
        20.0,
        volumetrics.height_base,
    ));
    content = content.child(slider(
        "Height density",
        "debug_render_height_density",
        0.0,
        0.1,
        volumetrics.height_density,
    ));
    content = content.child(slider(
        "Height falloff",
        "debug_render_height_falloff",
        0.01,
        2.0,
        volumetrics.height_falloff,
    ));
    content = content.child(slider(
        "Scattering",
        "debug_render_scattering",
        0.0,
        3.0,
        volumetrics.scattering,
    ));
    content = content.child(slider(
        "Extinction",
        "debug_render_extinction",
        0.0,
        3.0,
        volumetrics.extinction,
    ));
    content = content.child(slider(
        "IBL ambient",
        "debug_render_environment",
        0.0,
        3.0,
        volumetrics.environment_intensity,
    ));
    content = content.child(slider(
        "Anisotropy",
        "debug_render_anisotropy",
        -0.95,
        0.95,
        volumetrics.anisotropy,
    ));
    content = content.child(slider(
        "Max distance",
        "debug_render_max_distance",
        10.0,
        500.0,
        volumetrics.max_distance,
    ));
    content = content.child(labelled_radio_column(
        "Quality",
        "debug_render_quality",
        &QUALITY_OPTIONS
            .iter()
            .map(|quality| quality_label(*quality))
            .collect::<Vec<_>>(),
        quality_index(volumetrics.quality),
    ));

    content = content.child(heading("Clouds"));
    content = content.child(labelled_radio_row(
        "Mode",
        "debug_render_clouds_mode",
        &CloudMode::ALL.map(|mode| mode.label()),
        cloud_mode_index(clouds.mode),
    ));
    content = content.child(slider(
        "Coverage",
        "debug_render_cloud_coverage",
        0.0,
        1.0,
        clouds.layer.coverage,
    ));
    content = content.child(slider(
        "Softness",
        "debug_render_cloud_softness",
        0.0,
        1.0,
        clouds.layer.softness,
    ));
    content = content.child(slider(
        "Density",
        "debug_render_cloud_density",
        0.0,
        1.0,
        clouds.layer.density,
    ));
    content = content.child(slider(
        "Deck height (m)",
        "debug_render_cloud_altitude",
        -500.0,
        8000.0,
        clouds.layer.altitude,
    ));
    content = content.child(slider(
        "Thickness (m)",
        "debug_render_cloud_thickness",
        50.0,
        2000.0,
        clouds.layer.thickness,
    ));
    content = content.child(slider(
        "Feature size (m)",
        "debug_render_cloud_cell_size",
        100.0,
        4000.0,
        cloud_cell_size(clouds.layer.scale),
    ));
    content = content.child(slider(
        "Detail",
        "debug_render_cloud_detail",
        0.0,
        1.0,
        clouds.layer.detail,
    ));
    content = content.child(slider(
        "Sun strength",
        "debug_render_cloud_sun_strength",
        0.0,
        3.0,
        clouds.layer.sun_strength,
    ));
    content = content.child(toggle_row(
        "Temporal clouds",
        "debug_render_cloud_temporal",
        clouds.temporal_history,
    ));
    content = content.child(slider(
        "Cloud shadows",
        "debug_render_cloud_shadow",
        0.0,
        1.0,
        clouds.shadow_strength,
    ));
    content = content.child(slider(
        "Wind speed (m/s)",
        "debug_render_cloud_wind_speed",
        0.0,
        1000.0,
        clouds.layer.wind_speed,
    ));
    content = content.child(slider(
        "Wind dir (°)",
        "debug_render_cloud_wind_direction",
        -180.0,
        180.0,
        clouds.layer.wind_direction.to_degrees(),
    ));
    content = content.child(labelled_radio_column(
        "Raymarch quality",
        "debug_render_cloud_quality",
        &CLOUD_QUALITY_OPTIONS.map(|quality| quality.label()),
        cloud_quality_index(clouds.quality),
    ));

    content = content.child(heading("Sky"));
    if let Some(sky) = sky {
        content = content.child(slider(
            "Time of day",
            "debug_render_sky_hours",
            0.0,
            24.0,
            sky.hours,
        ));
        content = content.child(slider(
            "Azimuth",
            "debug_render_sky_azimuth",
            -180.0,
            180.0,
            sky.azimuth.to_degrees(),
        ));
        content = content.child(slider(
            "Day speed",
            "debug_render_sky_speed",
            0.0,
            0.5,
            sky.speed,
        ));
        content = content.child(toggle_row(
            "Pause sky clock",
            "debug_render_sky_paused",
            sky.paused,
        ));
        content = content.child(note(
            "Day speed 0 freezes the sun; Wind speed 0 freezes the clouds.",
        ));
    } else {
        content = content.child(note(
            "No SkyClock resource; dynamic sky controls are unavailable.",
        ));
    }

    content = content.child(heading("Debug overlays"));
    content = content.child(note(
        "Every overlay setting below is also searchable in Quick Settings (` or L1+R1).",
    ));
    content = content.child(subheading("Debug render overlay"));
    if let Some(debug) = debug {
        content = content.child(toggle_row(
            "Enable overlay",
            "debug_render_overlay",
            debug.enabled,
        ));
        let mut details = UiDocumentNode::new("debug_render_overlay_details")
            .layout(UiLayout::column().width_full().gap(4.0))
            .style(UiStyle::default().visible(debug.enabled));
        details = details.child(label("Bounds"));
        details = details.child(radio_row(
            &BOUNDS_OPTIONS
                .iter()
                .map(|bounds| bounds_label(*bounds))
                .collect::<Vec<_>>(),
            "debug_render_bounds",
            BOUNDS_OPTIONS
                .iter()
                .position(|bounds| *bounds == debug.bounds)
                .unwrap_or(0),
        ));
        details = details.child(toggle_row(
            "Camera / culling frustum",
            "debug_render_frustum",
            debug.frustum,
        ));
        details = details.child(toggle_row(
            "Light indicators",
            "debug_render_lights",
            debug.lights,
        ));
        details = details.child(toggle_row(
            "Model wireframe",
            "debug_render_wireframe",
            debug.wireframe,
        ));
        details = details.child(toggle_row(
            "World grid & axes",
            "debug_render_grid_axes",
            debug.grid_axes,
        ));
        details = details.child(toggle_row(
            "Shadow frusta",
            "debug_render_shadow_frusta",
            debug.shadow_frusta,
        ));
        details = details.child(toggle_row(
            "Selection highlight",
            "debug_render_selection",
            debug.selection,
        ));
        details = details.child(toggle_row(
            "Skeleton bones",
            "debug_render_bones",
            debug.bones,
        ));
        details = details.child(toggle_row(
            "Skin weights",
            "debug_render_weights",
            debug.weights,
        ));
        content = content.child(details);
    } else {
        content = content.child(note(
            "DebugModule is not installed; overlay categories are unavailable.",
        ));
    }

    content = content.child(subheading("Physics 3D"));
    if let Some(settings) = physics_3d {
        content = content.child(toggle_row(
            "Physics 3D overlay",
            "debug_render_physics3d",
            settings.enabled,
        ));
        let mut details = UiDocumentNode::new("debug_render_physics3d_details")
            .layout(UiLayout::column().width_full().gap(4.0))
            .style(UiStyle::default().visible(settings.enabled));
        details = details
            .child(toggle_row(
                "Colliders",
                "debug_render_physics3d_colliders",
                settings.colliders,
            ))
            .child(toggle_row(
                "Body axes",
                "debug_render_physics3d_axes",
                settings.axes,
            ))
            .child(toggle_row(
                "Contacts",
                "debug_render_physics3d_contacts",
                settings.contacts,
            ))
            .child(toggle_row(
                "Sensors",
                "debug_render_physics3d_sensors",
                settings.sensors,
            ));
        content = content.child(details);
    } else {
        content = content.child(note(
            "PhysicsDebug3D is not installed; 3D collider overlays are unavailable.",
        ));
    }

    content = content.child(subheading("Physics 2D"));
    if let Some(settings) = physics_2d {
        content = content.child(toggle_row(
            "Physics 2D overlay",
            "debug_render_physics2d",
            settings.enabled,
        ));
        let mut details = UiDocumentNode::new("debug_render_physics2d_details")
            .layout(UiLayout::column().width_full().gap(4.0))
            .style(UiStyle::default().visible(settings.enabled));
        details = details
            .child(toggle_row(
                "Colliders",
                "debug_render_physics2d_colliders",
                settings.colliders,
            ))
            .child(toggle_row(
                "Body axes",
                "debug_render_physics2d_axes",
                settings.axes,
            ))
            .child(toggle_row(
                "Contacts",
                "debug_render_physics2d_contacts",
                settings.contacts,
            ))
            .child(toggle_row(
                "Sensors",
                "debug_render_physics2d_sensors",
                settings.sensors,
            ));
        content = content.child(details);
    } else {
        content = content.child(note(
            "PhysicsDebug2D is not installed; 2D collider overlays are unavailable.",
        ));
    }

    content = content.child(subheading("Transforms"));
    if let Some(settings) = transform_debug {
        content = content.child(toggle_row(
            "Transform debug overlay",
            "debug_render_transforms",
            settings.enabled,
        ));
        let mut details = UiDocumentNode::new("debug_render_transforms_details")
            .layout(UiLayout::column().width_full().gap(4.0))
            .style(UiStyle::default().visible(settings.enabled));
        details = details
            .child(toggle_row(
                "Parent / child links",
                "debug_render_transforms_hierarchy",
                settings.hierarchy,
            ))
            .child(toggle_row(
                "Named slots",
                "debug_render_transforms_slots",
                settings.slots,
            ))
            .child(toggle_row(
                "Attachments",
                "debug_render_transforms_attachments",
                settings.attachments,
            ));
        content = content.child(details);
    } else {
        content = content.child(note(
            "TransformDebug is not installed; hierarchy overlays are unavailable.",
        ));
    }

    content = content.child(subheading("Audio"));
    if let Some(settings) = audio_debug {
        content = content.child(toggle_row(
            "Audio overlay",
            "debug_render_audio",
            settings.enabled,
        ));
        let mut details = UiDocumentNode::new("debug_render_audio_details")
            .layout(UiLayout::column().width_full().gap(4.0))
            .style(UiStyle::default().visible(settings.enabled));
        details = details
            .child(toggle_row(
                "Listener axes",
                "debug_render_audio_listener",
                settings.listener,
            ))
            .child(toggle_row(
                "Emitters",
                "debug_render_audio_emitters",
                settings.emitters,
            ))
            .child(toggle_row(
                "Distance rings",
                "debug_render_audio_distances",
                settings.distances,
            ))
            .child(toggle_row(
                "Zones",
                "debug_render_audio_zones",
                settings.zones,
            ));
        content = content.child(details);
    } else {
        content = content.child(note(
            "AudioDebug is not installed; audio overlays are unavailable.",
        ));
    }

    content = content.child(subheading("UI debug"));
    content = content.child(toggle_row(
        "Inspect UI",
        "debug_render_ui_debug",
        ui_debug.enabled,
    ));
    let mut ui_details = UiDocumentNode::new("debug_render_ui_details")
        .layout(UiLayout::column().width_full().gap(4.0))
        .style(UiStyle::default().visible(ui_debug.enabled));
    ui_details = ui_details
        .child(toggle_row(
            "Batches",
            "debug_render_ui_batches",
            ui_debug.batches,
        ))
        .child(toggle_row(
            "Clip rectangles",
            "debug_render_ui_clips",
            ui_debug.clips,
        ))
        .child(toggle_row(
            "Focus & hover",
            "debug_render_ui_focus",
            ui_debug.focus,
        ))
        .child(toggle_row(
            "Text bounds",
            "debug_render_ui_text",
            ui_debug.text_quads,
        ))
        .child(note_with_id(
            "debug_render_ui_stats",
            &format!(
                "{} nodes, {} commands, {:.2} ms layout",
                ui_stats.nodes, ui_stats.draw_commands, ui_stats.layout_ms
            ),
        ))
        .child(note_with_id(
            "debug_render_ui_text_stats",
            &format!(
                "{} atlas pages, {} hits / {} misses, {} raster",
                text_stats.atlas_pages,
                text_stats.cache_hits,
                text_stats.cache_misses,
                text_stats.rasterizations
            ),
        ));
    content = content.child(ui_details);

    content = content.child(heading("2D scene"));
    let scene_2d = world.get_resource::<Scene2DBatch>();
    content = content.child(note_with_id(
        "debug_render_2d_stats",
        &match scene_2d {
            Some(scene) => format!(
                "{} shapes, {} vertices, {} draws, {} culled",
                scene.stats.shapes,
                scene.stats.vertices,
                scene.stats.draw_calls,
                scene.stats.culled
            ),
            None => "Scene2DModule is not installed.".to_string(),
        },
    ));

    UiDocumentNode::new(WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(420.0)
                .height(560.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: ignit_ui::UiDimension::Length(840.0),
                    right: ignit_ui::UiDimension::Auto,
                    top: ignit_ui::UiDimension::Length(140.0),
                    bottom: ignit_ui::UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Rendering".into(),
            open: true,
        })
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            ..Default::default()
        }))
        .child(content)
}

fn heading(text: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("debug_render_heading_{text}"))
        .text(text)
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 13.0,
            weight: 600,
            ..Default::default()
        }))
}

fn subheading(text: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("debug_render_subheading_{text}"))
        .text(text)
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            weight: 600,
            color: ignit_ui::UiColor::token("text_muted"),
            ..Default::default()
        }))
}

fn label(text: &str) -> UiDocumentNode {
    label_with_id(&format!("debug_render_label_{text}"), text)
}

fn label_with_id(id: &str, text: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .text(text)
        .style(UiStyle::default().padding_text(label_text_style()))
}

fn note(text: &str) -> UiDocumentNode {
    note_with_id(&format!("debug_render_note_{}", note_id(text)), text)
}

fn note_with_id(id: &str, text: &str) -> UiDocumentNode {
    UiDocumentNode::new(id).text(text).style(
        UiStyle::default()
            .visible(true)
            .padding_text(note_text_style()),
    )
}

fn dropdown(id: &str, options: &[&str], selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(UiLayout::row().width_full().height(38.0).shrink(0.0))
        .widget(UiWidgetSpec::Dropdown {
            options: options.iter().map(|value| (*value).to_string()).collect(),
            selected,
            open: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            wrap: UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

fn toggle_row(label: &str, id: &str, on: bool) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(ROW_HEIGHT)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout {
                    flex_grow: 1.0,
                    ..Default::default()
                })
                .text(label)
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout::default().size(40.0, 22.0))
                .widget(UiWidgetSpec::Toggle { on }),
        )
}

fn slider(label: &str, id: &str, min: f32, max: f32, value: f32) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(ROW_HEIGHT)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(LABEL_WIDTH))
                .text(format!("{label} {}", compact(value)))
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    height: UiDimension::Length(22.0),
                    ..Default::default()
                })
                .widget(UiWidgetSpec::Slider { value, min, max })
                .focusable(),
        )
}

fn radio_row(options: &[&str], id: &str, selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .width_full()
                .height(RADIO_HEIGHT)
                .shrink(0.0),
        )
        .widget(UiWidgetSpec::RadioGroup {
            options: options.iter().map(|value| (*value).to_string()).collect(),
            selected,
            horizontal: true,
        })
        .focusable()
        .style(UiStyle::default().padding_text(label_text_style()))
}

fn labelled_radio_row(label: &str, id: &str, options: &[&str], selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(RADIO_HEIGHT)
                .gap(6.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(RADIO_LABEL_WIDTH))
                .text(label)
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    height: UiDimension::Length(22.0),
                    ..Default::default()
                })
                .widget(UiWidgetSpec::RadioGroup {
                    options: options.iter().map(|value| (*value).to_string()).collect(),
                    selected,
                    horizontal: true,
                })
                .focusable()
                .style(UiStyle::default().padding_text(label_text_style())),
        )
}

fn labelled_radio_column(
    label: &str,
    id: &str,
    options: &[&str],
    selected: usize,
) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width_full().height(16.0).shrink(0.0))
                .text(label)
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(
                    UiLayout::default()
                        .width_full()
                        .height(options.len() as f32 * 22.0)
                        .shrink(0.0),
                )
                .widget(UiWidgetSpec::RadioGroup {
                    options: options.iter().map(|value| (*value).to_string()).collect(),
                    selected,
                    horizontal: false,
                })
                .focusable()
                .style(UiStyle::default().padding_text(label_text_style())),
        )
}

fn label_text_style() -> UiTextStyle {
    UiTextStyle {
        size: 12.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    }
}

fn note_text_style() -> UiTextStyle {
    UiTextStyle {
        size: 10.0,
        color: UiColor::token("text_muted"),
        ..Default::default()
    }
}

fn note_id(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

pub(super) fn handle_event(world: &mut World, event: &UiEvent) -> bool {
    match event {
        UiEvent::ValueChanged { id, value, .. } => {
            let id = id.as_str();
            if id.starts_with("debug_render_ui_") {
                if let Some(on) = parse_bool(value) {
                    let changed =
                        if let Some(mut settings) = world.get_resource_mut::<UiDebugSettings>() {
                            match id {
                                "debug_render_ui_debug" => settings.enabled = on,
                                "debug_render_ui_batches" => settings.batches = on,
                                "debug_render_ui_clips" => settings.clips = on,
                                "debug_render_ui_focus" => settings.focus = on,
                                "debug_render_ui_text" => settings.text_quads = on,
                                _ => {}
                            }
                            true
                        } else {
                            false
                        };
                    if changed {
                        crate::mark_debug_dirty(world);
                    }
                }
                return true;
            }
            if id == "debug_render_physics3d" || id.starts_with("debug_render_physics3d_") {
                if let Some(on) = parse_bool(value) {
                    let changed = if let Some(mut settings) =
                        world.get_resource_mut::<PhysicsDebugSettings3D>()
                    {
                        match id {
                            "debug_render_physics3d" => settings.enabled = on,
                            "debug_render_physics3d_colliders" => settings.colliders = on,
                            "debug_render_physics3d_axes" => settings.axes = on,
                            "debug_render_physics3d_contacts" => settings.contacts = on,
                            "debug_render_physics3d_sensors" => settings.sensors = on,
                            _ => {}
                        }
                        true
                    } else {
                        false
                    };
                    if changed {
                        crate::mark_debug_dirty(world);
                    }
                }
                return true;
            }
            if id == "debug_render_physics2d" || id.starts_with("debug_render_physics2d_") {
                if let Some(on) = parse_bool(value) {
                    let changed = if let Some(mut settings) =
                        world.get_resource_mut::<PhysicsDebugSettings2D>()
                    {
                        match id {
                            "debug_render_physics2d" => settings.enabled = on,
                            "debug_render_physics2d_colliders" => settings.colliders = on,
                            "debug_render_physics2d_axes" => settings.axes = on,
                            "debug_render_physics2d_contacts" => settings.contacts = on,
                            "debug_render_physics2d_sensors" => settings.sensors = on,
                            _ => {}
                        }
                        true
                    } else {
                        false
                    };
                    if changed {
                        crate::mark_debug_dirty(world);
                    }
                }
                return true;
            }
            if id == "debug_render_transforms" || id.starts_with("debug_render_transforms_") {
                if let Some(on) = parse_bool(value) {
                    let changed = if let Some(mut settings) =
                        world.get_resource_mut::<TransformDebugSettings>()
                    {
                        match id {
                            "debug_render_transforms" => settings.enabled = on,
                            "debug_render_transforms_hierarchy" => {
                                settings.hierarchy = on;
                                if on {
                                    settings.enabled = true;
                                }
                            }
                            "debug_render_transforms_slots" => {
                                settings.slots = on;
                                if on {
                                    settings.enabled = true;
                                }
                            }
                            "debug_render_transforms_attachments" => {
                                settings.attachments = on;
                                if on {
                                    settings.enabled = true;
                                }
                            }
                            _ => {}
                        }
                        true
                    } else {
                        false
                    };
                    if changed {
                        crate::mark_debug_dirty(world);
                    }
                }
                return true;
            }
            if id == "debug_render_audio" || id.starts_with("debug_render_audio_") {
                if let Some(on) = parse_bool(value) {
                    let changed = if let Some(mut settings) =
                        world.get_resource_mut::<AudioDebugSettings>()
                    {
                        match id {
                            "debug_render_audio" => settings.enabled = on,
                            "debug_render_audio_listener" => settings.listener = on,
                            "debug_render_audio_emitters" => settings.emitters = on,
                            "debug_render_audio_distances" => settings.distances = on,
                            "debug_render_audio_zones" => settings.zones = on,
                            _ => {}
                        }
                        true
                    } else {
                        false
                    };
                    if changed {
                        crate::mark_debug_dirty(world);
                    }
                }
                return true;
            }
            match id {
                "debug_render_scale" => parse_f32(value).map(DebugMessage::SetRenderScale),
                "debug_render_scale_presets" => parse_index(value)
                    .and_then(|index| PRESET_PERCENTS.get(index).copied())
                    .map(DebugMessage::SetRenderScalePercent),
                "debug_render_adaptive" => {
                    parse_bool(value).map(DebugMessage::SetAdaptiveRenderScale)
                }
                "debug_render_target_fps" => parse_f32(value)
                    .map(|fps| DebugMessage::SetPerformanceTargetFps(fps.round() as u32)),
                "debug_render_frame_cap" => parse_bool(value).map(DebugMessage::SetFrameCapEnabled),
                "debug_render_frame_cap_fps" => {
                    parse_f32(value).map(|fps| DebugMessage::SetFrameCapFps(fps.round() as u32))
                }
                "debug_render_vsync" => parse_bool(value).map(DebugMessage::SetVsync),
                "debug_render_shadow_pcf" => parse_index(value)
                    .and_then(|index| PCF_OPTIONS.get(index).copied())
                    .map(DebugMessage::SetShadowPcf),
                "debug_render_deferred" => parse_bool(value).map(DebugMessage::SetDeferredEnabled),
                "debug_render_reflections" => {
                    parse_bool(value).map(DebugMessage::SetReflectionsEnabled)
                }
                "debug_render_reflection_intensity" => {
                    parse_f32(value).map(DebugMessage::SetReflectionIntensity)
                }
                "debug_render_dither" => parse_bool(value).map(DebugMessage::SetDither),
                "debug_render_exposure" => parse_f32(value).map(DebugMessage::SetExposure),
                "debug_render_contrast" => parse_f32(value).map(DebugMessage::SetContrast),
                "debug_render_bloom" => parse_bool(value).map(DebugMessage::SetBloomEnabled),
                "debug_render_bloom_threshold" => {
                    parse_f32(value).map(DebugMessage::SetBloomThreshold)
                }
                "debug_render_bloom_intensity" => {
                    parse_f32(value).map(DebugMessage::SetBloomIntensity)
                }
                "debug_render_light_glare" => parse_bool(value).map(DebugMessage::SetLightGlare),
                "debug_render_glare_stars" => parse_bool(value).map(DebugMessage::SetGlareStars),
                "debug_render_glare_arms" => parse_index(value)
                    .and_then(|index| GLARE_ARMS.get(index).copied())
                    .map(DebugMessage::SetGlareArms),
                "debug_render_glare_inner" => parse_f32(value).map(DebugMessage::SetGlareStarInner),
                "debug_render_glare_outer" => parse_f32(value).map(DebugMessage::SetGlareStarOuter),
                "debug_render_glare_length" => {
                    parse_f32(value).map(DebugMessage::SetGlareStarLength)
                }
                "debug_render_projection" => parse_index(value).and_then(|index| {
                    match index {
                        0 => Some(ProjectionMode::Perspective),
                        1 => Some(ProjectionMode::Orthographic),
                        _ => None,
                    }
                    .map(DebugMessage::SetProjection)
                }),
                "debug_render_ortho_forward" => parse_index(value).and_then(|index| {
                    match index {
                        0 => Some(OrthographicForwardMode::Dolly),
                        1 => Some(OrthographicForwardMode::Depth),
                        _ => None,
                    }
                    .map(DebugMessage::SetOrthoForwardMode)
                }),
                "debug_render_volumetrics" => {
                    parse_bool(value).map(DebugMessage::SetVolumetricsEnabled)
                }
                "debug_render_temporal" => {
                    parse_bool(value).map(DebugMessage::SetVolumetricTemporalHistory)
                }
                "debug_render_density" => parse_f32(value).map(DebugMessage::SetVolumetricDensity),
                "debug_render_height_base" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricHeightBase)
                }
                "debug_render_height_density" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricHeightDensity)
                }
                "debug_render_height_falloff" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricHeightFalloff)
                }
                "debug_render_scattering" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricScattering)
                }
                "debug_render_extinction" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricExtinction)
                }
                "debug_render_environment" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricEnvironmentIntensity)
                }
                "debug_render_anisotropy" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricAnisotropy)
                }
                "debug_render_max_distance" => {
                    parse_f32(value).map(DebugMessage::SetVolumetricMaxDistance)
                }
                "debug_render_quality" => parse_index(value)
                    .and_then(|index| QUALITY_OPTIONS.get(index).copied())
                    .map(DebugMessage::SetVolumetricQuality),
                "debug_render_clouds_mode" => parse_index(value)
                    .and_then(|index| CloudMode::ALL.get(index).copied())
                    .map(DebugMessage::SetCloudMode),
                "debug_render_cloud_coverage" => {
                    parse_f32(value).map(DebugMessage::SetCloudCoverage)
                }
                "debug_render_cloud_softness" => {
                    parse_f32(value).map(DebugMessage::SetCloudSoftness)
                }
                "debug_render_cloud_density" => parse_f32(value).map(DebugMessage::SetCloudDensity),
                "debug_render_cloud_altitude" => {
                    parse_f32(value).map(DebugMessage::SetCloudAltitude)
                }
                "debug_render_cloud_thickness" => {
                    parse_f32(value).map(DebugMessage::SetCloudThickness)
                }
                "debug_render_cloud_cell_size" => {
                    parse_f32(value).map(DebugMessage::SetCloudCellSize)
                }
                "debug_render_cloud_detail" => parse_f32(value).map(DebugMessage::SetCloudDetail),
                "debug_render_cloud_sun_strength" => {
                    parse_f32(value).map(DebugMessage::SetCloudSunStrength)
                }
                "debug_render_cloud_temporal" => {
                    parse_bool(value).map(DebugMessage::SetCloudTemporalHistory)
                }
                "debug_render_cloud_shadow" => {
                    parse_f32(value).map(DebugMessage::SetCloudShadowStrength)
                }
                "debug_render_cloud_quality" => parse_index(value)
                    .and_then(|index| CLOUD_QUALITY_OPTIONS.get(index).copied())
                    .map(DebugMessage::SetCloudQuality),
                "debug_render_cloud_wind_speed" => {
                    parse_f32(value).map(DebugMessage::SetCloudWindSpeed)
                }
                "debug_render_cloud_wind_direction" => parse_f32(value)
                    .map(|degrees| DebugMessage::SetCloudWindDirection(degrees.to_radians())),
                "debug_render_sky_hours" => parse_f32(value).map(DebugMessage::SetSkyHours),
                "debug_render_sky_azimuth" => parse_f32(value)
                    .map(|degrees| DebugMessage::SetSkyAzimuth(degrees.to_radians())),
                "debug_render_sky_speed" => parse_f32(value).map(DebugMessage::SetSkySpeed),
                "debug_render_sky_paused" => parse_bool(value).map(DebugMessage::SetSkyPaused),
                "debug_render_overlay" => parse_bool(value).map(DebugMessage::SetDebugOverlay),
                "debug_render_bounds" => parse_index(value)
                    .and_then(|index| BOUNDS_OPTIONS.get(index).copied())
                    .map(DebugMessage::SetDebugBounds),
                "debug_render_frustum" => parse_bool(value).map(DebugMessage::SetDebugFrustum),
                "debug_render_lights" => parse_bool(value).map(DebugMessage::SetDebugLights),
                "debug_render_wireframe" => parse_bool(value).map(DebugMessage::SetDebugWireframe),
                "debug_render_grid_axes" => parse_bool(value).map(DebugMessage::SetDebugGridAxes),
                "debug_render_shadow_frusta" => {
                    parse_bool(value).map(DebugMessage::SetDebugShadowFrusta)
                }
                "debug_render_selection" => parse_bool(value).map(DebugMessage::SetDebugSelection),
                "debug_render_bones" => parse_bool(value).map(DebugMessage::SetDebugBones),
                "debug_render_weights" => parse_bool(value).map(DebugMessage::SetDebugWeights),
                _ => None,
            }
            .map(|message| {
                crate::handle_debug_message_world(message, world);
                true
            })
            .unwrap_or(false)
        }
        UiEvent::Action { action, .. } if action.name == "debug_render_hide" => {
            crate::handle_debug_message_world(
                DebugMessage::HideNextPanel(PanelId::Rendering),
                world,
            );
            true
        }
        _ => false,
    }
}

pub(super) fn refresh(world: &mut World) {
    let settings = world
        .get_resource::<RenderSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let camera_controls = world
        .get_resource::<CameraControlSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let volumetrics = world
        .get_resource::<VolumetricSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let clouds = world
        .get_resource::<CloudSettings>()
        .map(|settings| *settings)
        .unwrap_or(CloudSettings {
            mode: CloudMode::Off,
            ..CloudSettings::default()
        });
    let projection = active_projection(world);
    let shadow_pcf = world
        .get_resource::<ShadowSettings>()
        .map(|settings| settings.pcf)
        .unwrap_or_default();
    let sky = world.get_resource::<SkyClock>().map(|clock| *clock);
    let debug = world
        .get_resource::<DebugToggleState>()
        .map(|toggle| toggle.settings);

    sync_slider(
        world,
        "debug_render_scale",
        "Render scale",
        settings.render_scale,
        2,
        "",
    );
    set_radio(
        world,
        "debug_render_scale_presets",
        preset_index(settings.render_scale),
    );
    set_toggle(
        world,
        "debug_render_adaptive",
        settings.adaptive_render_scale,
    );

    sync_slider(
        world,
        "debug_render_target_fps",
        "Target FPS",
        settings.target_fps as f32,
        0,
        "",
    );
    set_toggle(
        world,
        "debug_render_frame_cap",
        settings.fps_limit.is_some(),
    );
    sync_slider(
        world,
        "debug_render_frame_cap_fps",
        "Cap FPS",
        settings.fps_limit.unwrap_or(settings.target_fps) as f32,
        0,
        "",
    );
    super::set_visible_by_id(
        world,
        "debug_render_frame_cap_fps_row",
        settings.fps_limit.is_some(),
    );
    set_toggle(world, "debug_render_vsync", settings.vsync_enabled);

    let aa_index = AA_OPTIONS
        .iter()
        .position(|mode| *mode == settings.anti_aliasing)
        .unwrap_or(0);
    poll_dropdown(world, "debug_render_aa", aa_index, |index| {
        Some(DebugMessage::SetAntiAliasing(AA_OPTIONS[index]))
    });
    let smaa_visible = settings.anti_aliasing == AntiAliasing::Smaa;
    super::set_visible_by_id(world, "debug_render_smaa", smaa_visible);
    super::set_visible_by_id(world, "debug_render_smaa_label", smaa_visible);
    let smaa_index = SMAA_OPTIONS
        .iter()
        .position(|quality| *quality == settings.smaa_quality)
        .unwrap_or(2);
    poll_dropdown(world, "debug_render_smaa", smaa_index, |index| {
        Some(DebugMessage::SetSmaaQuality(SMAA_OPTIONS[index]))
    });
    let current_light = crate::light_camera::selected_light(world);
    let lights = crate::light_camera::light_options(world);
    poll_dropdown_label(world, "debug_render_light_camera", |label| {
        let next = if label == LIGHT_CAMERA_OFF {
            None
        } else {
            lights
                .iter()
                .find(|(_, text)| text == label)
                .map(|(entity, _)| *entity)
        };
        (next != current_light).then_some(DebugMessage::SetLightCamera(next))
    });
    let selected_light = crate::light_camera::selected_light(world);
    let mut light_camera_options = Vec::with_capacity(lights.len() + 1);
    light_camera_options.push(LIGHT_CAMERA_OFF.to_string());
    light_camera_options.extend(lights.iter().map(|(_, label)| label.clone()));
    let light_camera_option_refs: Vec<&str> =
        light_camera_options.iter().map(String::as_str).collect();
    let light_camera_selected = selected_light
        .and_then(|entity| {
            lights
                .iter()
                .position(|(candidate, _)| *candidate == entity)
        })
        .map(|index| index + 1)
        .unwrap_or(0);
    sync_dropdown(
        world,
        "debug_render_light_camera",
        &light_camera_option_refs,
        light_camera_selected,
    );

    set_radio(
        world,
        "debug_render_shadow_pcf",
        PCF_OPTIONS
            .iter()
            .position(|pcf| *pcf == shadow_pcf)
            .unwrap_or(3),
    );
    set_toggle(world, "debug_render_deferred", settings.deferred_enabled);
    set_toggle(
        world,
        "debug_render_reflections",
        settings.reflections_enabled,
    );
    sync_slider(
        world,
        "debug_render_reflection_intensity",
        "Reflection intensity",
        settings.reflection_intensity,
        2,
        "",
    );
    set_toggle(world, "debug_render_dither", settings.dither);

    sync_slider(
        world,
        "debug_render_exposure",
        "Exposure",
        settings.exposure,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_contrast",
        "Contrast",
        settings.contrast,
        2,
        "",
    );
    set_toggle(world, "debug_render_bloom", settings.bloom_enabled);
    sync_slider(
        world,
        "debug_render_bloom_threshold",
        "Bloom threshold",
        settings.bloom_threshold,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_bloom_intensity",
        "Bloom intensity",
        settings.bloom_intensity,
        2,
        "",
    );
    set_toggle(world, "debug_render_light_glare", settings.light_glare);
    set_toggle(world, "debug_render_glare_stars", settings.glare_stars);
    set_radio(
        world,
        "debug_render_glare_arms",
        GLARE_ARMS
            .iter()
            .position(|arms| *arms == settings.glare_star_arms)
            .unwrap_or(2),
    );
    sync_slider(
        world,
        "debug_render_glare_inner",
        "Star inner",
        settings.glare_star_inner,
        3,
        "",
    );
    sync_slider(
        world,
        "debug_render_glare_outer",
        "Star outer",
        settings.glare_star_outer,
        3,
        "",
    );
    sync_slider(
        world,
        "debug_render_glare_length",
        "Star length",
        settings.glare_star_length,
        1,
        "",
    );
    let star_controls = settings.light_glare;
    let star_shape_controls = star_controls && settings.glare_stars;
    super::set_visible_by_id(world, "debug_render_glare_stars_row", star_controls);
    super::set_visible_by_id(world, "debug_render_glare_arms_row", star_shape_controls);
    super::set_visible_by_id(world, "debug_render_glare_inner_row", star_shape_controls);
    super::set_visible_by_id(world, "debug_render_glare_outer_row", star_shape_controls);
    super::set_visible_by_id(world, "debug_render_glare_length_row", star_shape_controls);

    set_radio(
        world,
        "debug_render_projection",
        match projection {
            Some(ProjectionMode::Orthographic) => 1,
            _ => 0,
        },
    );
    super::set_visible_by_id(world, "debug_render_projection_note", projection.is_none());
    super::set_visible_by_id(
        world,
        "debug_render_ortho_forward_row",
        projection == Some(ProjectionMode::Orthographic),
    );
    set_radio(
        world,
        "debug_render_ortho_forward",
        match camera_controls.orthographic_forward {
            OrthographicForwardMode::Dolly => 0,
            OrthographicForwardMode::Depth => 1,
        },
    );

    set_toggle(world, "debug_render_volumetrics", volumetrics.enabled);
    set_toggle(world, "debug_render_temporal", volumetrics.temporal_history);
    sync_slider(
        world,
        "debug_render_density",
        "Base density",
        volumetrics.density,
        3,
        "",
    );
    sync_slider(
        world,
        "debug_render_height_base",
        "Base height (Y)",
        volumetrics.height_base,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_height_density",
        "Height density",
        volumetrics.height_density,
        3,
        "",
    );
    sync_slider(
        world,
        "debug_render_height_falloff",
        "Height falloff",
        volumetrics.height_falloff,
        3,
        "",
    );
    sync_slider(
        world,
        "debug_render_scattering",
        "Scattering",
        volumetrics.scattering,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_extinction",
        "Extinction",
        volumetrics.extinction,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_environment",
        "IBL ambient",
        volumetrics.environment_intensity,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_anisotropy",
        "Anisotropy",
        volumetrics.anisotropy,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_max_distance",
        "Max distance",
        volumetrics.max_distance,
        0,
        "",
    );
    set_radio(
        world,
        "debug_render_quality",
        quality_index(volumetrics.quality),
    );

    set_radio(
        world,
        "debug_render_clouds_mode",
        cloud_mode_index(clouds.mode),
    );
    sync_slider(
        world,
        "debug_render_cloud_coverage",
        "Coverage",
        clouds.layer.coverage,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_softness",
        "Softness",
        clouds.layer.softness,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_density",
        "Density",
        clouds.layer.density,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_altitude",
        "Deck height (m)",
        clouds.layer.altitude,
        0,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_thickness",
        "Thickness (m)",
        clouds.layer.thickness,
        0,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_cell_size",
        "Feature size (m)",
        cloud_cell_size(clouds.layer.scale),
        0,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_detail",
        "Detail",
        clouds.layer.detail,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_sun_strength",
        "Sun strength",
        clouds.layer.sun_strength,
        2,
        "",
    );
    set_toggle(
        world,
        "debug_render_cloud_temporal",
        clouds.temporal_history,
    );
    sync_slider(
        world,
        "debug_render_cloud_shadow",
        "Cloud shadows",
        clouds.shadow_strength,
        2,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_wind_speed",
        "Wind speed (m/s)",
        clouds.layer.wind_speed,
        1,
        "",
    );
    sync_slider(
        world,
        "debug_render_cloud_wind_direction",
        "Wind dir (°)",
        clouds.layer.wind_direction.to_degrees(),
        0,
        "",
    );
    set_radio(
        world,
        "debug_render_cloud_quality",
        cloud_quality_index(clouds.quality),
    );

    if let Some(sky) = sky {
        sync_slider(
            world,
            "debug_render_sky_hours",
            "Time of day",
            sky.hours,
            1,
            " h",
        );
        sync_slider(
            world,
            "debug_render_sky_azimuth",
            "Azimuth",
            sky.azimuth.to_degrees(),
            0,
            "°",
        );
        sync_slider(
            world,
            "debug_render_sky_speed",
            "Day speed",
            sky.speed,
            2,
            "",
        );
        set_toggle(world, "debug_render_sky_paused", sky.paused);
    }

    if let Some(debug) = debug {
        set_toggle(world, "debug_render_overlay", debug.enabled);
        super::set_visible_by_id(world, "debug_render_overlay_details", debug.enabled);
        set_radio(
            world,
            "debug_render_bounds",
            BOUNDS_OPTIONS
                .iter()
                .position(|bounds| *bounds == debug.bounds)
                .unwrap_or(0),
        );
        set_toggle(world, "debug_render_frustum", debug.frustum);
        set_toggle(world, "debug_render_lights", debug.lights);
        set_toggle(world, "debug_render_wireframe", debug.wireframe);
        set_toggle(world, "debug_render_grid_axes", debug.grid_axes);
        set_toggle(world, "debug_render_shadow_frusta", debug.shadow_frusta);
        set_toggle(world, "debug_render_selection", debug.selection);
        set_toggle(world, "debug_render_bones", debug.bones);
        set_toggle(world, "debug_render_weights", debug.weights);
    }

    if let Some(settings) = world
        .get_resource::<PhysicsDebugSettings3D>()
        .map(|settings| *settings)
    {
        set_toggle(world, "debug_render_physics3d", settings.enabled);
        super::set_visible_by_id(world, "debug_render_physics3d_details", settings.enabled);
        set_toggle(
            world,
            "debug_render_physics3d_colliders",
            settings.colliders,
        );
        set_toggle(world, "debug_render_physics3d_axes", settings.axes);
        set_toggle(world, "debug_render_physics3d_contacts", settings.contacts);
        set_toggle(world, "debug_render_physics3d_sensors", settings.sensors);
    }
    if let Some(settings) = world
        .get_resource::<PhysicsDebugSettings2D>()
        .map(|settings| *settings)
    {
        set_toggle(world, "debug_render_physics2d", settings.enabled);
        super::set_visible_by_id(world, "debug_render_physics2d_details", settings.enabled);
        set_toggle(
            world,
            "debug_render_physics2d_colliders",
            settings.colliders,
        );
        set_toggle(world, "debug_render_physics2d_axes", settings.axes);
        set_toggle(world, "debug_render_physics2d_contacts", settings.contacts);
        set_toggle(world, "debug_render_physics2d_sensors", settings.sensors);
    }
    if let Some(settings) = world
        .get_resource::<TransformDebugSettings>()
        .map(|settings| *settings)
    {
        set_toggle(world, "debug_render_transforms", settings.enabled);
        super::set_visible_by_id(world, "debug_render_transforms_details", settings.enabled);
        set_toggle(
            world,
            "debug_render_transforms_hierarchy",
            settings.hierarchy,
        );
        set_toggle(world, "debug_render_transforms_slots", settings.slots);
        set_toggle(
            world,
            "debug_render_transforms_attachments",
            settings.attachments,
        );
    }
    if let Some(settings) = world
        .get_resource::<AudioDebugSettings>()
        .map(|settings| *settings)
    {
        set_toggle(world, "debug_render_audio", settings.enabled);
        super::set_visible_by_id(world, "debug_render_audio_details", settings.enabled);
        set_toggle(world, "debug_render_audio_listener", settings.listener);
        set_toggle(world, "debug_render_audio_emitters", settings.emitters);
        set_toggle(world, "debug_render_audio_distances", settings.distances);
        set_toggle(world, "debug_render_audio_zones", settings.zones);
    }

    let ui_debug = world
        .get_resource::<UiDebugSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    let ui_stats = world
        .get_resource::<UiStats>()
        .map(|stats| *stats)
        .unwrap_or_default();
    let text_stats = world
        .get_resource::<UiTextStats>()
        .map(|stats| *stats)
        .unwrap_or_default();
    set_toggle(world, "debug_render_ui_debug", ui_debug.enabled);
    set_toggle(world, "debug_render_ui_batches", ui_debug.batches);
    set_toggle(world, "debug_render_ui_clips", ui_debug.clips);
    set_toggle(world, "debug_render_ui_focus", ui_debug.focus);
    set_toggle(world, "debug_render_ui_text", ui_debug.text_quads);
    super::set_visible_by_id(world, "debug_render_ui_details", ui_debug.enabled);
    super::set_text(
        world,
        "debug_render_ui_stats",
        format!(
            "{} nodes, {} commands, {:.2} ms layout",
            ui_stats.nodes, ui_stats.draw_commands, ui_stats.layout_ms
        ),
    );
    super::set_text(
        world,
        "debug_render_ui_text_stats",
        format!(
            "{} atlas pages, {} hits / {} misses, {} raster",
            text_stats.atlas_pages,
            text_stats.cache_hits,
            text_stats.cache_misses,
            text_stats.rasterizations
        ),
    );

    let scene_2d_stats = world.get_resource::<Scene2DBatch>().map(|scene| {
        format!(
            "{} shapes, {} vertices, {} draws, {} culled",
            scene.stats.shapes, scene.stats.vertices, scene.stats.draw_calls, scene.stats.culled
        )
    });
    super::set_text(
        world,
        "debug_render_2d_stats",
        scene_2d_stats.unwrap_or_else(|| "Scene2DModule is not installed.".to_string()),
    );

    let open = world
        .get_resource::<DebugUiState>()
        .map(|state| state.is_next_panel_visible(PanelId::Rendering))
        .unwrap_or(false);
    if let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&WINDOW_ID.into()))
    {
        super::set_panel_open(world, entity, open);
    }
}

pub(super) fn sync_slider(
    world: &mut World,
    id: &str,
    label: &str,
    value: f32,
    decimals: usize,
    suffix: &str,
) {
    set_slider(world, id, value);
    super::set_text(
        world,
        &format!("{id}_label"),
        format!("{label} {value:.decimals$}{suffix}"),
    );
}

fn set_slider(world: &mut World, id: &str, value: f32) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Slider { value: current, .. } = &mut widget.spec
        && (*current - value).abs() > 1.0e-4
    {
        *current = value;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

pub(super) fn set_slider_max(world: &mut World, id: &str, max: f32) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Slider { max: current, .. } = &mut widget.spec
        && (*current - max).abs() > 1.0e-4
    {
        *current = max;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

fn set_toggle(world: &mut World, id: &str, on: bool) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Toggle { on: current } = &mut widget.spec
        && *current != on
    {
        *current = on;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

pub(super) fn set_radio(world: &mut World, id: &str, selected: usize) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::RadioGroup {
            selected: current, ..
        } = &mut widget.spec
        && *current != selected
    {
        *current = selected;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

pub(super) fn poll_dropdown(
    world: &mut World,
    id: &str,
    expected: usize,
    message: impl Fn(usize) -> Option<DebugMessage>,
) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let selected = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|widget| match widget.spec {
            UiWidgetSpec::Dropdown { selected, .. } => Some(selected),
            _ => None,
        });
    if let Some(selected) = selected
        && selected != expected
        && let Some(message) = message(selected)
    {
        crate::handle_debug_message_world(message, world);
    }
}

/// Dispatches from the selected label instead of its index.
///
/// The light list can change while the panel is open; labels embed the entity
/// index, so they stay stable when unrelated lights are added or removed.
fn poll_dropdown_label(
    world: &mut World,
    id: &str,
    message: impl Fn(&str) -> Option<DebugMessage>,
) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let selected = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|widget| match widget.spec {
            UiWidgetSpec::Dropdown {
                options, selected, ..
            } => options.get(selected).cloned(),
            _ => None,
        });
    if let Some(label) = selected
        && let Some(message) = message(&label)
    {
        crate::handle_debug_message_world(message, world);
    }
}

/// Replaces a dropdown's options and selection in place.
pub(super) fn sync_dropdown(world: &mut World, id: &str, options: &[&str], selected: usize) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Dropdown {
            options: current,
            selected: current_selected,
            ..
        } = &mut widget.spec
    {
        let next: Vec<String> = options.iter().map(|option| (*option).to_string()).collect();
        if *current != next {
            *current = next;
            changed = true;
        }
        if *current_selected != selected {
            *current_selected = selected;
            changed = true;
        }
    }
    if changed {
        super::mark_dirty(world, entity, UiDirty::PAINT | UiDirty::TEXT);
    }
}

fn active_projection(world: &World) -> Option<ProjectionMode> {
    let active = world.get_resource::<ActiveCamera>()?.0;
    world
        .component_debug(TypeId::of::<CameraDescriptor>(), &active)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<CameraDescriptor>()
                .map(|camera| camera.projection_mode)
        })
}

fn parse_f32(value: &str) -> Option<f32> {
    value.parse().ok()
}

fn parse_bool(value: &str) -> Option<bool> {
    value.parse().ok()
}

fn parse_index(value: &str) -> Option<usize> {
    value.parse().ok()
}

fn compact(value: f32) -> String {
    let mut text = format!("{value:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn preset_index(scale: f32) -> usize {
    let percent = (scale * 100.0).round() as u32;
    PRESET_PERCENTS
        .iter()
        .position(|preset| *preset == percent)
        .unwrap_or(PRESET_CUSTOM)
}

fn cloud_mode_index(mode: CloudMode) -> usize {
    CloudMode::ALL
        .iter()
        .position(|candidate| *candidate == mode)
        .unwrap_or(0)
}

fn cloud_cell_size(scale: f32) -> f32 {
    1.0 / scale.max(1.0e-6)
}

fn cloud_quality_index(quality: CloudQuality) -> usize {
    CLOUD_QUALITY_OPTIONS
        .iter()
        .position(|candidate| *candidate == quality)
        .unwrap_or(1)
}

fn quality_index(quality: VolumetricQuality) -> usize {
    match quality {
        VolumetricQuality::Low => 0,
        VolumetricQuality::Medium => 1,
        VolumetricQuality::High => 2,
        VolumetricQuality::Mobile => 3,
        VolumetricQuality::Custom { .. } => 1,
    }
}

fn quality_label(quality: VolumetricQuality) -> &'static str {
    match quality {
        VolumetricQuality::Low => "Low",
        VolumetricQuality::Medium => "Medium",
        VolumetricQuality::High => "High",
        VolumetricQuality::Mobile => "Mobile",
        VolumetricQuality::Custom { .. } => "Custom",
    }
}

fn bounds_label(bounds: BoundsMode) -> &'static str {
    match bounds {
        BoundsMode::Off => "Off",
        BoundsMode::Spheres => "Spheres",
        BoundsMode::Boxes => "Boxes",
        BoundsMode::Both => "Both",
    }
}

fn label_aa(mode: AntiAliasing) -> &'static str {
    match mode {
        AntiAliasing::Off => "Off",
        AntiAliasing::Fxaa => "FXAA",
        AntiAliasing::Smaa => "SMAA",
        AntiAliasing::Taa => "TAA",
    }
}

fn label_smaa(quality: SmaaQuality) -> &'static str {
    match quality {
        SmaaQuality::Low => "Low",
        SmaaQuality::Medium => "Medium",
        SmaaQuality::High => "High",
        SmaaQuality::Ultra => "Ultra",
    }
}

fn find(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

#[cfg(test)]
mod tests {
    use ignit_debug_render::DebugRenderSettings;
    use ignit_ecs_bridge::{CameraDirty, ShadowLayerCount};
    use ignit_physics::{PhysicsDiagnostics, PhysicsDiagnostics2D, PhysicsDiagnostics3D};
    use ignit_ui::UiId;
    use winit::keyboard::KeyCode;

    use super::*;
    use crate::next::build_document;

    fn test_world() -> World {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));

        let camera = world.spawn_entity();
        world
            .attach_component(&camera, CameraDescriptor::default())
            .expect("camera attach");
        world.insert_resource(ActiveCamera(camera));

        world.insert_resource(RenderSettings {
            target_fps: 90,
            fps_limit: Some(120),
            contrast: 1.3,
            light_glare: true,
            glare_stars: true,
            glare_star_arms: 6,
            debug_shadow_layer: 2,
            bloom_enabled: true,
            ..RenderSettings::default()
        });
        world.insert_resource(VolumetricSettings {
            enabled: true,
            anisotropy: 0.25,
            height_base: 1.5,
            ..VolumetricSettings::default()
        });

        world.insert_resource(SkyClock {
            hours: 8.5,
            azimuth: 0.5,
            speed: 0.1,
            paused: true,
            cloud_drift: [0.0; 2],
        });
        world.insert_resource(ShadowSettings {
            pcf: ShadowPcf::Four,
        });
        world.insert_resource(ShadowLayerCount(4));
        world.insert_resource(CameraControlSettings {
            orthographic_forward: OrthographicForwardMode::Depth,
            ..Default::default()
        });
        world.insert_resource(PhysicsDebugSettings3D::default());
        world.insert_resource(PhysicsDebugSettings2D::default());
        world.insert_resource(TransformDebugSettings::default());
        world.insert_resource(AudioDebugSettings::default());
        world.insert_resource(ignit_ui::UiDebugSettings::default());
        world.insert_resource(DebugToggleState {
            key: Some(KeyCode::F3),
            modifiers: winit::keyboard::ModifiersState::empty(),
            was_pressed: false,
            settings: DebugRenderSettings {
                enabled: true,
                bounds: BoundsMode::Both,
                frustum: true,
                lights: true,
                wireframe: true,
                grid_axes: true,
                shadow_frusta: true,
                selection: true,
                bones: true,
                weights: true,
                weight_entity: None,
                weight_joint: None,
            },
        });

        world
    }

    fn widget(world: &World, id: &str) -> UiWidget {
        let entity = find(world, id).unwrap_or_else(|| panic!("{id} exists"));
        world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(entity.index).cloned())
            .unwrap_or_else(|| panic!("{id} has a widget"))
    }

    fn text(world: &World, id: &str) -> String {
        let entity = find(world, id).unwrap_or_else(|| panic!("{id} exists"));
        world
            .get_component_store::<ignit_ui::UiText>()
            .and_then(|store| store.get_component(entity.index).cloned())
            .map(|text| text.value)
            .unwrap_or_else(|| panic!("{id} has text"))
    }

    fn visible(world: &World, id: &str) -> Option<bool> {
        let entity = find(world, id).unwrap_or_else(|| panic!("{id} exists"));
        world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(entity.index).cloned())
            .and_then(|style| style.visible)
    }

    fn slider_value(world: &World, id: &str) -> f32 {
        match widget(world, id).spec {
            UiWidgetSpec::Slider { value, .. } => value,
            other => panic!("{id} is a slider, got {other:?}"),
        }
    }

    fn selected(world: &World, id: &str) -> usize {
        match widget(world, id).spec {
            UiWidgetSpec::RadioGroup { selected, .. } => selected,
            other => panic!("{id} is a radio group, got {other:?}"),
        }
    }

    fn send(world: &mut World, id: &str, value: &str) {
        handle_event(
            world,
            &UiEvent::ValueChanged {
                entity: Entity::new(0, 0),
                id: UiId::from(id),
                value: value.into(),
            },
        );
    }

    #[test]
    fn rendering_content_scrolls_within_the_window() {
        let mut world = test_world();
        let (root, _) = build_document(&mut world).expect("document");
        crate::next::set_visible(&mut world, root, true);

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let scroll = find(&world, "debug_render_scroll").expect("scroll entity");
        let state = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| store.get_component(scroll.index).copied())
            .expect("scroll state");
        assert!(
            state.content_size.height > state.viewport_size.height,
            "content {:?} viewport {:?}",
            state.content_size,
            state.viewport_size
        );
    }

    #[test]
    fn overlay_subsections_match_the_quick_settings_groups() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");
        for heading in [
            "Debug render overlay",
            "Physics 3D",
            "Physics 2D",
            "Transforms",
            "Audio",
            "UI debug",
        ] {
            assert!(
                find(&world, &format!("debug_render_subheading_{heading}")).is_some(),
                "missing subsection {heading}"
            );
        }
    }

    #[test]
    fn rendering_panel_leaves_physics_data_to_the_performance_panel() {
        let mut world = test_world();
        let snapshot = PhysicsDiagnostics {
            body_count: 3,
            collider_count: 4,
            ..Default::default()
        };
        world.insert_resource(PhysicsDiagnostics2D::from(snapshot));
        world.insert_resource(PhysicsDiagnostics3D::from(snapshot));
        let _ = build_document(&mut world).expect("document");

        assert!(find(&world, "debug_render_heading_Physics").is_none());
        assert!(find(&world, "debug_render_physics_2d").is_none());
        assert!(find(&world, "debug_render_physics_3d").is_none());
    }

    #[test]
    fn rendering_panel_exposes_the_full_control_set() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        for id in [
            "debug_render_scale_presets",
            "debug_render_scale",
            "debug_render_adaptive",
            "debug_render_target_fps",
            "debug_render_frame_cap",
            "debug_render_frame_cap_fps",
            "debug_render_vsync",
            "debug_render_aa",
            "debug_render_smaa_label",
            "debug_render_smaa",
            "debug_render_light_camera",
            "debug_render_shadow_pcf",
            "debug_render_deferred",
            "debug_render_reflections",
            "debug_render_reflection_intensity",
            "debug_render_dither",
            "debug_render_exposure",
            "debug_render_contrast",
            "debug_render_bloom",
            "debug_render_bloom_threshold",
            "debug_render_bloom_intensity",
            "debug_render_light_glare",
            "debug_render_glare_stars",
            "debug_render_glare_arms",
            "debug_render_glare_inner",
            "debug_render_glare_outer",
            "debug_render_glare_length",
            "debug_render_projection",
            "debug_render_ortho_forward",
            "debug_render_volumetrics",
            "debug_render_temporal",
            "debug_render_density",
            "debug_render_height_base",
            "debug_render_height_density",
            "debug_render_height_falloff",
            "debug_render_scattering",
            "debug_render_extinction",
            "debug_render_environment",
            "debug_render_anisotropy",
            "debug_render_max_distance",
            "debug_render_quality",
            "debug_render_clouds_mode",
            "debug_render_cloud_coverage",
            "debug_render_cloud_softness",
            "debug_render_cloud_density",
            "debug_render_cloud_altitude",
            "debug_render_cloud_thickness",
            "debug_render_cloud_cell_size",
            "debug_render_cloud_detail",
            "debug_render_cloud_sun_strength",
            "debug_render_cloud_temporal",
            "debug_render_cloud_shadow",
            "debug_render_cloud_quality",
            "debug_render_cloud_wind_speed",
            "debug_render_cloud_wind_direction",
            "debug_render_sky_hours",
            "debug_render_sky_azimuth",
            "debug_render_sky_speed",
            "debug_render_sky_paused",
            "debug_render_overlay",
            "debug_render_bounds",
            "debug_render_frustum",
            "debug_render_lights",
            "debug_render_wireframe",
            "debug_render_grid_axes",
            "debug_render_shadow_frusta",
            "debug_render_selection",
            "debug_render_bones",
            "debug_render_weights",
            "debug_render_transforms",
            "debug_render_transforms_hierarchy",
            "debug_render_transforms_slots",
            "debug_render_transforms_attachments",
        ] {
            assert!(find(&world, id).is_some(), "missing {id}");
        }

        assert!((slider_value(&world, "debug_render_target_fps") - 90.0).abs() < 1.0e-4);
        assert!(matches!(
            widget(&world, "debug_render_frame_cap").spec,
            UiWidgetSpec::Toggle { on: true }
        ));
        assert!((slider_value(&world, "debug_render_frame_cap_fps") - 120.0).abs() < 1.0e-4);
        assert_eq!(selected(&world, "debug_render_shadow_pcf"), 1);
        assert!((slider_value(&world, "debug_render_contrast") - 1.3).abs() < 1.0e-4);
        assert_eq!(selected(&world, "debug_render_glare_arms"), 1);
        assert_eq!(selected(&world, "debug_render_projection"), 0);
        assert_eq!(selected(&world, "debug_render_ortho_forward"), 1);
        assert!((slider_value(&world, "debug_render_anisotropy") - 0.25).abs() < 1.0e-4);
        assert_eq!(selected(&world, "debug_render_quality"), 1);
        assert!((slider_value(&world, "debug_render_sky_hours") - 8.5).abs() < 1.0e-4);
        assert!(matches!(
            widget(&world, "debug_render_sky_paused").spec,
            UiWidgetSpec::Toggle { on: true }
        ));
        assert_eq!(selected(&world, "debug_render_bounds"), 3);
        assert!(matches!(
            widget(&world, "debug_render_overlay").spec,
            UiWidgetSpec::Toggle { on: true }
        ));
        assert_eq!(visible(&world, "debug_render_glare_inner_row"), Some(true));
        assert_eq!(
            visible(&world, "debug_render_frame_cap_fps_row"),
            Some(true)
        );
    }

    #[test]
    fn cloud_feature_size_and_deck_height_are_independent() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        send(&mut world, "debug_render_cloud_cell_size", "500");
        let after_cell = *world
            .get_resource::<CloudSettings>()
            .expect("cloud settings");
        assert!((after_cell.layer.scale - 1.0 / 500.0).abs() < 1.0e-6);
        assert_eq!(
            after_cell.layer.altitude,
            CloudSettings::default().layer.altitude
        );

        send(&mut world, "debug_render_cloud_altitude", "3000");
        let after_height = *world
            .get_resource::<CloudSettings>()
            .expect("cloud settings");
        assert!((after_height.layer.altitude - 3000.0).abs() < 1.0e-6);
        assert!((after_height.layer.scale - 1.0 / 500.0).abs() < 1.0e-6);
    }

    #[test]
    fn cloud_wind_controls_update_the_runtime_settings() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        send(&mut world, "debug_render_cloud_wind_speed", "0.1");
        send(&mut world, "debug_render_cloud_wind_direction", "90");

        let clouds = *world
            .get_resource::<CloudSettings>()
            .expect("cloud settings");
        assert!((clouds.layer.wind_speed - 0.1).abs() < 1.0e-6);
        assert!((clouds.layer.wind_direction - std::f32::consts::FRAC_PI_2).abs() < 1.0e-6);
    }

    #[test]
    fn cloud_volume_controls_update_the_runtime_settings() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        send(&mut world, "debug_render_cloud_thickness", "900");
        send(&mut world, "debug_render_cloud_temporal", "false");
        send(&mut world, "debug_render_cloud_shadow", "0.25");
        send(&mut world, "debug_render_cloud_quality", "2");
        send(&mut world, "debug_render_clouds_mode", "2");

        let clouds = *world
            .get_resource::<CloudSettings>()
            .expect("cloud settings");
        assert!((clouds.layer.thickness - 900.0).abs() < 1.0e-6);
        assert!(!clouds.temporal_history);
        assert!((clouds.shadow_strength - 0.25).abs() < 1.0e-6);
        assert_eq!(clouds.quality, ignit_ecs_bridge::CloudQuality::High);
        assert_eq!(clouds.mode, CloudMode::Volume);
    }

    #[test]
    fn toggles_and_sliders_update_the_mirrored_resources() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        send(&mut world, "debug_render_frame_cap", "false");
        assert_eq!(
            world.get_resource::<RenderSettings>().unwrap().fps_limit,
            None
        );

        send(&mut world, "debug_render_frame_cap", "true");
        assert_eq!(
            world.get_resource::<RenderSettings>().unwrap().fps_limit,
            Some(90)
        );

        send(&mut world, "debug_render_target_fps", "120");
        send(&mut world, "debug_render_scale_presets", "1");
        send(&mut world, "debug_render_contrast", "1.7");
        send(&mut world, "debug_render_glare_arms", "2");
        send(&mut world, "debug_render_bounds", "2");
        send(&mut world, "debug_render_sky_hours", "6.5");
        send(&mut world, "debug_render_sky_paused", "false");
        send(&mut world, "debug_render_volumetrics", "false");
        send(&mut world, "debug_render_overlay", "false");

        let render = *world.get_resource::<RenderSettings>().unwrap();
        assert_eq!(render.target_fps, 120);
        assert!((render.render_scale - 0.75).abs() < 1.0e-4);
        assert!(!render.adaptive_render_scale);
        assert!((render.contrast - 1.7).abs() < 1.0e-4);
        assert_eq!(render.glare_star_arms, 8);

        let debug = world.get_resource::<DebugToggleState>().unwrap().settings;
        assert_eq!(debug.bounds, BoundsMode::Boxes);
        assert!(!debug.enabled);

        assert!(!world.get_resource::<VolumetricSettings>().unwrap().enabled);
        let sky = *world.get_resource::<SkyClock>().unwrap();
        assert!(!sky.paused);
        assert!((sky.hours - 6.5).abs() < 1.0e-4);

        refresh(&mut world);
        assert_eq!(text(&world, "debug_render_contrast_label"), "Contrast 1.70");
        assert_eq!(selected(&world, "debug_render_glare_arms"), 2);
        assert_eq!(visible(&world, "debug_render_overlay_details"), Some(false));
    }

    #[test]
    fn projection_radio_selects_the_active_camera_mode() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");
        let active = world.get_resource::<ActiveCamera>().unwrap().0;

        send(&mut world, "debug_render_projection", "1");

        let camera = world
            .get_component_store::<CameraDescriptor>()
            .and_then(|store| store.get_component(active.index).cloned())
            .expect("camera descriptor");
        assert_eq!(camera.projection_mode, ProjectionMode::Orthographic);
        assert!(
            world
                .get_component_store::<CameraDirty>()
                .and_then(|store| store.get_component(active.index).copied())
                .is_some_and(|dirty| dirty.0),
            "projection changes mark the camera dirty"
        );

        refresh(&mut world);
        assert_eq!(selected(&world, "debug_render_projection"), 1);
        assert_eq!(
            visible(&world, "debug_render_ortho_forward_row"),
            Some(true)
        );

        send(&mut world, "debug_render_projection", "0");
        let camera = world
            .get_component_store::<CameraDescriptor>()
            .and_then(|store| store.get_component(active.index).cloned())
            .expect("camera descriptor");
        assert_eq!(camera.projection_mode, ProjectionMode::Perspective);
    }

    fn set_dropdown_selected(world: &mut World, id: &str, index: usize) {
        let entity = find(world, id).unwrap_or_else(|| panic!("{id} exists"));
        if let Some(store) = world.get_component_store_mut::<UiWidget>()
            && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
            && let UiWidgetSpec::Dropdown { selected, .. } = &mut widget.spec
        {
            *selected = index;
        }
    }

    #[test]
    fn light_camera_dropdown_views_a_light_and_restores_the_camera() {
        use cgmath::{Point3, Vector3};
        use ignit_ecs_bridge::{LightDescriptor, Position, Rotation};

        let mut world = test_world();
        let camera = world.get_resource::<ActiveCamera>().unwrap().0;
        let original = Point3::new(1.0, 2.0, 3.0);
        world
            .attach_component(&camera, Position(original))
            .expect("camera position");
        world
            .attach_component(&camera, Rotation::identity())
            .expect("camera rotation");
        world.insert_resource(crate::light_camera::DebugLightCamera::default());

        let light = world.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 1.0).with_range(20.0),
            Position(Point3::new(6.0, 7.0, 8.0)),
        ));
        let _ = build_document(&mut world).expect("document");
        refresh(&mut world);

        let options = match widget(&world, "debug_render_light_camera").spec {
            UiWidgetSpec::Dropdown { options, .. } => options,
            other => panic!("light camera is a dropdown, got {other:?}"),
        };
        assert_eq!(options.first().map(String::as_str), Some(LIGHT_CAMERA_OFF));
        let light_index = options
            .iter()
            .position(|label| label == &format!("Point light #{}", light.index))
            .expect("light option");

        set_dropdown_selected(&mut world, "debug_render_light_camera", light_index);
        refresh(&mut world);

        assert_eq!(crate::light_camera::selected_light(&world), Some(light));
        assert_eq!(
            world
                .get_component_store::<Position>()
                .and_then(|store| store.get_component(camera.index).copied())
                .expect("camera position")
                .0,
            Point3::new(6.0, 7.0, 8.0)
        );

        set_dropdown_selected(&mut world, "debug_render_light_camera", 0);
        refresh(&mut world);

        assert_eq!(crate::light_camera::selected_light(&world), None);
        assert_eq!(
            world
                .get_component_store::<Position>()
                .and_then(|store| store.get_component(camera.index).copied())
                .expect("camera position")
                .0,
            original
        );
    }

    #[test]
    fn physics_and_audio_overlay_toggles_update_their_resources() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");

        send(&mut world, "debug_render_physics3d", "true");
        send(&mut world, "debug_render_physics3d_axes", "true");
        send(&mut world, "debug_render_physics3d_contacts", "false");
        let physics3d = *world
            .get_resource::<PhysicsDebugSettings3D>()
            .expect("physics 3d settings");
        assert!(physics3d.enabled);
        assert!(physics3d.axes);
        assert!(!physics3d.contacts);

        send(&mut world, "debug_render_physics2d", "true");
        send(&mut world, "debug_render_physics2d_axes", "true");
        let physics2d = *world
            .get_resource::<PhysicsDebugSettings2D>()
            .expect("physics 2d settings");
        assert!(physics2d.enabled);
        assert!(physics2d.axes);

        send(&mut world, "debug_render_audio", "true");
        send(&mut world, "debug_render_audio_listener", "false");
        let audio = *world
            .get_resource::<AudioDebugSettings>()
            .expect("audio debug settings");
        assert!(audio.enabled);
        assert!(!audio.listener);

        send(&mut world, "debug_render_transforms", "true");
        send(&mut world, "debug_render_transforms_slots", "false");
        let transforms = *world
            .get_resource::<TransformDebugSettings>()
            .expect("transform debug settings");
        assert!(transforms.enabled);
        assert!(!transforms.slots);

        refresh(&mut world);
        assert!(matches!(
            widget(&world, "debug_render_physics3d").spec,
            UiWidgetSpec::Toggle { on: true }
        ));
        assert_eq!(
            visible(&world, "debug_render_physics3d_details"),
            Some(true)
        );
        assert_eq!(
            visible(&world, "debug_render_physics2d_details"),
            Some(true)
        );
        assert_eq!(visible(&world, "debug_render_audio_details"), Some(true));
        assert_eq!(
            visible(&world, "debug_render_transforms_details"),
            Some(true)
        );
    }

    #[test]
    fn ui_debug_toggles_update_the_render_settings() {
        let mut world = test_world();
        world.insert_resource(ignit_ui::UiDebugSettings::default());

        send(&mut world, "debug_render_ui_debug", "true");
        send(&mut world, "debug_render_ui_batches", "false");
        send(&mut world, "debug_render_ui_text", "true");

        let settings = world
            .get_resource::<ignit_ui::UiDebugSettings>()
            .map(|settings| *settings)
            .unwrap();
        assert!(settings.enabled);
        assert!(!settings.batches);
        assert!(settings.text_quads);
    }
}
