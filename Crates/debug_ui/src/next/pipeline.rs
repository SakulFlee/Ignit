//! Pipeline overview panel.
//!
//! Shows every render stage as a live tile sampled from the renderer's stage
//! atlas, with per-stage GPU timings, channel blending, and drill-in to the
//! fullscreen debug view.

use ignit_app::RenderSettings;
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    FrameTimings, PlanarReflectionSettings, STAGE_GPU_AA, STAGE_GPU_GBUFFER,
    STAGE_GPU_LIGHT_CULLING, STAGE_GPU_REFLECTIONS, STAGE_GPU_SCENE_TOTAL, STAGE_GPU_SHADOW,
    STAGE_GPU_VOLUMETRICS, ShadowCubeFaceCount, ShadowLayerCount, VolumetricSettings,
};
use ignit_renderer::{AntiAliasing, BLOOM_MIP_LEVELS, DebugChannel, DebugView};
use ignit_ui::{
    DEBUG_VIEW_ATLAS_TEXTURE, UiAction, UiBorder, UiColor, UiDimension, UiDisplay, UiDocumentNode,
    UiEvent, UiImage, UiImageStyle, UiLayout, UiStyle, UiTextStyle, UiTextWrap, UiTrack, UiWidget,
    UiWidgetSpec,
};

use crate::state::{DebugMessage, PanelId};

pub(super) const WINDOW_ID: &str = "debug_pipeline_window";

const SELECT_ACTION: &str = "debug_pipeline_select";
const RESPONSE_ACTION: &str = "debug_pipeline_hide";
const CHANNEL_ACTION: &str = "debug_pipeline_channel_toggle";
const TILE_GAP: f32 = 8.0;
/// Smallest width a stage tile is allowed to shrink to before the grid uses
/// fewer columns.
const TILE_MIN_WIDTH: f32 = 170.0;
/// Upper bound on grid columns; keeps thumbnails useful on very wide panels.
const TILE_MAX_COLUMNS: usize = 6;
const TILE_DEFAULT_WIDTH: f32 = 220.0;
const ROW_HEIGHT: f32 = 24.0;
const RADIO_HEIGHT: f32 = 26.0;
const LABEL_WIDTH: f32 = 120.0;

pub(super) fn build(world: &World) -> UiDocumentNode {
    let settings = render_settings(world);
    let layer_count = shadow_layer_count(world);
    let face_count = point_face_count(world);
    let mut content = UiDocumentNode::new("debug_pipeline_scroll").layout(
        UiLayout::column()
            .absolute()
            .inset(ignit_ui::UiEdges {
                left: UiDimension::Length(8.0),
                right: UiDimension::Length(8.0),
                top: UiDimension::Length(34.0),
                bottom: UiDimension::Length(8.0),
            })
            .gap(6.0),
    );
    content = content.scroll();

    content = content.child(heading("Render stages"));
    content = content.child(note(
        "Live tiles of every buffer the renderer can inspect. Click a tile to view it fullscreen; click it again to turn the view off.",
    ));

    let grid = UiLayout {
        display: UiDisplay::Grid,
        grid_template_columns: vec![UiTrack::Fr(1.0); 4],
        ..UiLayout::default()
    }
    .width_full()
    .gap(TILE_GAP);
    let mut grid_node = UiDocumentNode::new("debug_pipeline_grid").layout(grid);
    for (index, stage) in DebugView::TILES.into_iter().enumerate() {
        grid_node = grid_node.child(tile(stage, index));
    }
    content = content.child(grid_node);

    content = content.child(heading("Inspection"));
    let views = available_views(world, &settings);
    content = content.child(dropdown(
        "debug_pipeline_view",
        &views.iter().map(|view| view.label()).collect::<Vec<_>>(),
        views
            .iter()
            .position(|view| *view == settings.debug_view)
            .unwrap_or(0),
    ));
    content = content.child(channel_row(&settings));
    content = content.child(note(
        "Channels are blended into one image; alpha is added as luminance. Turn all four off for black.",
    ));
    content = content.child(slider(
        "Exposure",
        "debug_pipeline_exposure",
        0.0,
        4.0,
        settings.debug_exposure,
    ));
    content = content.child(note(
        "Exposure curves HDR stages before they reach the LDR tiles. 0 shows raw clipped values.",
    ));

    content = content.child(heading("Bloom"));
    content = content.child(
        slider(
            "Bloom mip",
            "debug_pipeline_bloom_mip",
            0.0,
            (BLOOM_MIP_LEVELS - 1) as f32,
            settings.debug_bloom_mip as f32,
        )
        .style(UiStyle::default().visible(settings.bloom_enabled)),
    );
    content = content.child(note_with_id(
        "debug_pipeline_bloom_status",
        &bloom_status(world, &settings),
    ));

    content = content.child(heading("Volumetrics"));
    content = content.child(
        slider(
            "Volume slice",
            "debug_pipeline_volume_slice",
            0.0,
            (volume_slices(world) - 1) as f32,
            settings.debug_volume_slice as f32,
        )
        .style(UiStyle::default().visible(volumetrics_enabled(world))),
    );
    content = content.child(note_with_id(
        "debug_pipeline_volume_status",
        &volume_status(world, &settings),
    ));

    content = content.child(heading("Shadow maps"));
    content = content.child(labelled_dropdown(
        "Layer",
        "debug_pipeline_shadow_layer",
        &layer_options(layer_count),
        (settings.debug_shadow_layer as usize).min(layer_count - 1),
    ));
    content = content.child(labelled_dropdown(
        "Point face",
        "debug_pipeline_point_face",
        &face_options(face_count),
        (settings.debug_point_face as usize).min(face_count - 1),
    ));

    UiDocumentNode::new(WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(760.0)
                .height(680.0)
                .absolute()
                .inset(ignit_ui::UiEdges {
                    left: UiDimension::Length(60.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(60.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "Pipeline".into(),
            open: true,
        })
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            ..Default::default()
        }))
        .child(content)
}

pub(super) fn handle_event(world: &mut World, event: &UiEvent) -> bool {
    match event {
        UiEvent::ValueChanged { id, value, .. } => match id.as_str() {
            "debug_pipeline_view" => parse_index(value)
                .and_then(|index| dropdown_label(world, "debug_pipeline_view", index))
                .and_then(|label| {
                    DebugView::ALL
                        .into_iter()
                        .find(|view| view.label() == label)
                })
                .map(DebugMessage::SetDebugView),
            "debug_pipeline_exposure" => parse_f32(value).map(DebugMessage::SetDebugExposure),
            "debug_pipeline_bloom_mip" => {
                parse_f32(value).map(|mip| DebugMessage::SetDebugBloomMip(mip.round() as u32))
            }
            "debug_pipeline_volume_slice" => parse_f32(value)
                .map(|slice| DebugMessage::SetDebugVolumeSlice(slice.round() as u32)),
            "debug_pipeline_shadow_layer" => {
                parse_index(value).map(|layer| DebugMessage::SetDebugShadowLayer(layer as u32))
            }
            "debug_pipeline_point_face" => {
                parse_index(value).map(|face| DebugMessage::SetDebugPointFace(face as u32))
            }
            id if channel_from_id(id).is_some() => {
                let channel = channel_from_id(id).expect("channel id");
                parse_bool(value).map(|enabled| DebugMessage::SetDebugChannel { channel, enabled })
            }
            _ => None,
        }
        .map(|message| {
            crate::handle_debug_message_world(message, world);
            true
        })
        .unwrap_or(false),
        UiEvent::Action { action, .. } if action.name == SELECT_ACTION => {
            if let Some(stage) = action.payload.as_deref().and_then(|label| {
                DebugView::ALL
                    .into_iter()
                    .find(|view| view.label() == label)
            }) {
                let current = render_settings(world).debug_view;
                let next = if current == stage {
                    DebugView::Off
                } else {
                    stage
                };
                crate::handle_debug_message_world(DebugMessage::SetDebugView(next), world);
            }
            true
        }
        UiEvent::Action { action, .. } if action.name == CHANNEL_ACTION => {
            if let Some(channel) = action
                .payload
                .as_deref()
                .and_then(|label| DebugChannel::ALL.into_iter().find(|c| c.label() == label))
            {
                let settings = render_settings(world);
                crate::handle_debug_message_world(
                    DebugMessage::SetDebugChannel {
                        channel,
                        enabled: !settings.debug_channels.contains(channel),
                    },
                    world,
                );
            }
            true
        }
        UiEvent::Action { action, .. } if action.name == RESPONSE_ACTION => {
            crate::handle_debug_message_world(
                DebugMessage::HideNextPanel(PanelId::Pipeline),
                world,
            );
            true
        }
        _ => false,
    }
}

pub(super) fn refresh(world: &mut World) {
    let settings = render_settings(world);
    // Sync rather than poll: the dropdown and the stage tiles also change the
    // fullscreen selection, so a stale widget must follow the settings instead
    // of writing its old value back.
    let views = available_views(world, &settings);
    let view_labels = views.iter().map(|view| view.label()).collect::<Vec<_>>();
    let view_index = views
        .iter()
        .position(|view| *view == settings.debug_view)
        .unwrap_or(0);
    super::rendering::sync_dropdown(world, "debug_pipeline_view", &view_labels, view_index);

    for channel in DebugChannel::ALL {
        set_checkbox(
            world,
            &channel_id(channel),
            settings.debug_channels.contains(channel),
        );
    }

    super::rendering::sync_slider(
        world,
        "debug_pipeline_exposure",
        "Exposure",
        settings.debug_exposure,
        2,
        "",
    );

    let bloom = settings.bloom_enabled;
    super::set_visible_by_id(world, "debug_pipeline_bloom_mip_row", bloom);
    super::rendering::sync_slider(
        world,
        "debug_pipeline_bloom_mip",
        "Bloom mip",
        settings.debug_bloom_mip as f32,
        0,
        "",
    );
    super::set_text(
        world,
        "debug_pipeline_bloom_status",
        bloom_status(world, &settings),
    );

    let volumetrics = volumetrics_enabled(world);
    let slices = volume_slices(world);
    super::set_visible_by_id(world, "debug_pipeline_volume_slice_row", volumetrics);
    super::rendering::set_slider_max(world, "debug_pipeline_volume_slice", (slices - 1) as f32);
    super::rendering::sync_slider(
        world,
        "debug_pipeline_volume_slice",
        "Volume slice",
        settings.debug_volume_slice.min(slices - 1) as f32,
        0,
        "",
    );
    super::set_text(
        world,
        "debug_pipeline_volume_status",
        volume_status(world, &settings),
    );

    let layer_count = shadow_layer_count(world);
    let face_count = point_face_count(world);
    let layers = layer_options(layer_count);
    let layer_refs = layers.iter().map(String::as_str).collect::<Vec<_>>();
    super::rendering::sync_dropdown(
        world,
        "debug_pipeline_shadow_layer",
        &layer_refs,
        (settings.debug_shadow_layer as usize).min(layer_count - 1),
    );
    let faces = face_options(face_count);
    let face_refs = faces.iter().map(String::as_str).collect::<Vec<_>>();
    super::rendering::sync_dropdown(
        world,
        "debug_pipeline_point_face",
        &face_refs,
        (settings.debug_point_face as usize).min(face_count - 1),
    );

    sync_grid(world);

    let selected = settings.debug_view;
    if selected != DebugView::Off && !stage_available(world, &settings, selected) {
        crate::handle_debug_message_world(DebugMessage::SetDebugView(DebugView::Off), world);
    }
    let gpu_ms = {
        let timings = world.get_resource::<FrameTimings>();
        DebugView::TILES
            .iter()
            .map(|stage| {
                gpu_stage_index(*stage)
                    .and_then(|stage_index| {
                        timings
                            .as_ref()
                            .and_then(|timings| timings.samples().get(stage_index))
                    })
                    .map(|sample| sample.last_ms)
                    // Values that would render as "0.00 ms" are not useful.
                    .filter(|ms| *ms >= 0.005)
            })
            .collect::<Vec<_>>()
    };
    for (index, stage) in DebugView::TILES.iter().enumerate() {
        let available = stage_available(world, &settings, *stage);
        super::set_visible_by_id(world, &format!("debug_pipeline_tile_{index}"), available);
        if !available {
            continue;
        }
        set_tile_selected(world, index, *stage == settings.debug_view);
        let label = match gpu_ms[index] {
            Some(ms) => format!("{} {ms:.2} ms", stage.short_label()),
            None => stage.short_label().to_string(),
        };
        super::set_text(world, &format!("debug_pipeline_tile_{index}_label"), label);
    }
}

fn tile(stage: DebugView, index: usize) -> UiDocumentNode {
    let select = || UiAction::new(SELECT_ACTION).payload(stage.label());
    let fill = || {
        UiLayout::default().absolute().inset(ignit_ui::UiEdges {
            left: UiDimension::Length(0.0),
            right: UiDimension::Length(0.0),
            top: UiDimension::Length(0.0),
            bottom: UiDimension::Length(0.0),
        })
    };
    // The image paints after a host border, so the selection outline is a
    // separate sibling layered on top of it.
    let image = UiDocumentNode::new(format!("debug_pipeline_tile_{index}_image"))
        .layout(fill())
        .image(UiImage::new(DEBUG_VIEW_ATLAS_TEXTURE))
        .action(select())
        .focusable()
        .style(
            UiStyle::default()
                .background(UiColor::rgba([0.02, 0.02, 0.03, 1.0]))
                .image(UiImageStyle {
                    uv: stage.tile_uv().unwrap_or([0.0, 0.0, 1.0, 1.0]),
                    ..Default::default()
                }),
        );
    let outline = UiDocumentNode::new(format!("debug_pipeline_tile_{index}_outline"))
        .layout(fill())
        .style(
            UiStyle::default()
                .border(UiBorder {
                    width: 2.0,
                    color: UiColor::rgba([0.35, 0.75, 1.0, 0.95]),
                })
                .visible(false),
        );
    UiDocumentNode::new(format!("debug_pipeline_tile_{index}"))
        .layout(UiLayout::column().gap(2.0).shrink(0.0))
        .action(select())
        .child(
            UiDocumentNode::new(format!("debug_pipeline_tile_{index}_frame"))
                .layout(
                    UiLayout::default()
                        .width_full()
                        .height((TILE_DEFAULT_WIDTH * 9.0 / 16.0).round())
                        .shrink(0.0),
                )
                .child(image)
                .child(outline),
        )
        .child(
            UiDocumentNode::new(format!("debug_pipeline_tile_{index}_label"))
                .layout(UiLayout::default().width_full().height(16.0).shrink(0.0))
                .text(stage.short_label())
                .action(select())
                .style(UiStyle::default().padding_text(tile_label_style())),
        )
}

fn channel_row(settings: &RenderSettings) -> UiDocumentNode {
    let mut row = UiDocumentNode::new("debug_pipeline_channels").layout(
        UiLayout::row()
            .width_full()
            .height(RADIO_HEIGHT)
            .gap(4.0)
            .align_items(ignit_ui::UiAlign::Center)
            .shrink(0.0),
    );
    for channel in DebugChannel::ALL {
        row = row.child(channel_toggle(
            channel,
            settings.debug_channels.contains(channel),
        ));
    }
    row
}

fn channel_toggle(channel: DebugChannel, checked: bool) -> UiDocumentNode {
    let id = channel_id(channel);
    let toggle = || UiAction::new(CHANNEL_ACTION).payload(channel.label());
    UiDocumentNode::new(format!("{id}_group"))
        .layout(
            UiLayout::row()
                .width(64.0)
                .height(22.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(16.0))
                .text(channel.label())
                .action(toggle())
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout::default().size(20.0, 20.0))
                .widget(UiWidgetSpec::Checkbox { checked })
                .focusable(),
        )
}

/// Resizes the tile grid to the panel width.
///
/// The tiles are direct children of a wrapping row, so changing their width
/// reflows the columns without rebuilding the document.
fn sync_grid(world: &mut World) {
    let Some(entity) = find(world, "debug_pipeline_scroll") else {
        return;
    };
    // A scroll container's computed rect can be its content size; the
    // viewport size is the width the tiles actually have to fit into.
    let width = world
        .get_component_store::<ignit_ui::UiScroll>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|scroll| scroll.viewport_size.width)
        })
        .filter(|width| *width > 1.0)
        .or_else(|| {
            world
                .get_component_store::<ignit_ui::UiComputed>()
                .and_then(|store| {
                    store
                        .get_component(entity.index)
                        .map(|computed| computed.rect.width)
                })
        });
    let Some(width) = width else {
        return;
    };
    let columns = (((width + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP)).floor() as usize)
        .clamp(1, TILE_MAX_COLUMNS);
    set_grid_columns(world, columns);
    let tile_width =
        ((width - TILE_GAP * columns.saturating_sub(1) as f32) / columns as f32).max(80.0);
    let tile_height = (tile_width * 9.0 / 16.0).round();
    for index in 0..DebugView::TILES.len() {
        set_layout_height(
            world,
            &format!("debug_pipeline_tile_{index}_frame"),
            tile_height,
        );
    }
}

fn set_grid_columns(world: &mut World, columns: usize) {
    let Some(entity) = find(world, "debug_pipeline_grid") else {
        return;
    };
    let Some(current) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    let next = vec![UiTrack::Fr(1.0); columns.max(1)];
    if current.grid_template_columns == next {
        return;
    }
    let mut layout = current.clone();
    layout.grid_template_columns = next;
    let _ = world.attach_component(&entity, layout);
    super::mark_dirty(world, entity, ignit_ui::UiDirty::LAYOUT);
}

fn set_layout_height(world: &mut World, id: &str, height: f32) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let Some(current) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    if current.height == UiDimension::Length(height) {
        return;
    }
    let mut layout = current.clone();
    layout.height = UiDimension::Length(height);
    let _ = world.attach_component(&entity, layout);
    super::mark_dirty(world, entity, ignit_ui::UiDirty::LAYOUT);
}

/// Dims unavailable stages and outlines the fullscreen selection.
fn set_tile_selected(world: &mut World, index: usize, selected: bool) {
    super::set_visible_by_id(
        world,
        &format!("debug_pipeline_tile_{index}_outline"),
        selected,
    );
}

fn set_checkbox(world: &mut World, id: &str, checked: bool) {
    let Some(entity) = find(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Checkbox { checked: current } = &mut widget.spec
        && *current != checked
    {
        *current = checked;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

fn render_settings(world: &World) -> RenderSettings {
    world
        .get_resource::<RenderSettings>()
        .map(|settings| *settings)
        .unwrap_or_default()
}

fn planar_reflection_enabled(world: &World) -> bool {
    world
        .get_resource::<PlanarReflectionSettings>()
        .is_some_and(|settings| settings.enabled)
}

fn volumetrics_enabled(world: &World) -> bool {
    world
        .get_resource::<VolumetricSettings>()
        .is_some_and(|settings| settings.enabled)
}

fn volume_slices(world: &World) -> u32 {
    let settings = world
        .get_resource::<VolumetricSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    // The froxel depth does not depend on the X/Y resolution.
    settings.quality.resolved_grid(1, 1, settings.max_distance)[2].max(1)
}

fn shadow_layer_count(world: &World) -> usize {
    world
        .get_resource::<ShadowLayerCount>()
        .map_or(0, |count| count.0 as usize)
        .max(1)
}

fn point_face_count(world: &World) -> usize {
    world
        .get_resource::<ShadowCubeFaceCount>()
        .map_or(0, |count| count.0 as usize)
        .max(1)
}

fn layer_options(count: usize) -> Vec<String> {
    (0..count.max(1))
        .map(|index| format!("Layer {index}"))
        .collect()
}

fn face_options(count: usize) -> Vec<String> {
    (0..count.max(1))
        .map(|index| format!("Face {index}"))
        .collect()
}

fn bloom_status(world: &World, settings: &RenderSettings) -> String {
    if !settings.bloom_enabled {
        return "Bloom is disabled in the Rendering panel.".to_string();
    }
    if !stage_available(world, settings, DebugView::Bloom) {
        return "Bloom is enabled but has no intensity.".to_string();
    }
    format!(
        "Mip {} of {} (mip 0 is half resolution).",
        settings.debug_bloom_mip.min((BLOOM_MIP_LEVELS - 1) as u32),
        BLOOM_MIP_LEVELS - 1
    )
}

fn volume_status(world: &World, settings: &RenderSettings) -> String {
    if !volumetrics_enabled(world) {
        return "Volumetrics are disabled in the Rendering panel.".to_string();
    }
    let slices = volume_slices(world);
    format!(
        "Slice {} of {}; slices run from the camera outward.",
        settings.debug_volume_slice.min(slices - 1),
        slices - 1
    )
}

fn available_views(world: &World, settings: &RenderSettings) -> Vec<DebugView> {
    DebugView::ALL
        .into_iter()
        .filter(|view| *view == DebugView::Off || stage_available(world, settings, *view))
        .collect()
}

fn dropdown_label(world: &World, id: &str, index: usize) -> Option<String> {
    let entity = find(world, id)?;
    world.get_component_store::<UiWidget>().and_then(|store| {
        store
            .get_component(entity.index)
            .and_then(|widget| match &widget.spec {
                UiWidgetSpec::Dropdown { options, .. } => options.get(index).cloned(),
                _ => None,
            })
    })
}

fn stage_available(world: &World, settings: &RenderSettings, stage: DebugView) -> bool {
    match stage {
        DebugView::Off => false,
        DebugView::GbufferAlbedo
        | DebugView::GbufferNormal
        | DebugView::GbufferMaterial
        | DebugView::GbufferEmissive
        | DebugView::LightGrid => settings.deferred_enabled,
        DebugView::Bloom => settings.bloom_enabled && settings.bloom_intensity > 0.0,
        DebugView::Glare => {
            settings.bloom_enabled && settings.bloom_intensity > 0.0 && settings.light_glare
        }
        DebugView::Volumetrics => volumetrics_enabled(world),
        DebugView::Reflections | DebugView::ReflectionDelta | DebugView::EnvironmentSpecular => {
            settings.reflections_enabled && settings.deferred_enabled
        }
        DebugView::PlanarReflection => {
            settings.reflections_enabled
                && settings.deferred_enabled
                && planar_reflection_enabled(world)
        }
        DebugView::ShadowMap => world
            .get_resource::<ShadowLayerCount>()
            .is_some_and(|count| count.0 > 0),
        DebugView::PointShadowMap => world
            .get_resource::<ShadowCubeFaceCount>()
            .is_some_and(|count| count.0 > 0),
        DebugView::TaaColor | DebugView::TaaHistory => settings.anti_aliasing == AntiAliasing::Taa,
        DebugView::SmaaEdges | DebugView::SmaaBlend => settings.anti_aliasing == AntiAliasing::Smaa,
        DebugView::FxaaInput => settings.anti_aliasing == AntiAliasing::Fxaa,
        DebugView::SceneColor | DebugView::Depth => true,
    }
}

fn gpu_stage_index(stage: DebugView) -> Option<usize> {
    match stage {
        DebugView::SceneColor => Some(STAGE_GPU_SCENE_TOTAL),
        DebugView::Depth
        | DebugView::GbufferAlbedo
        | DebugView::GbufferNormal
        | DebugView::GbufferMaterial
        | DebugView::GbufferEmissive => Some(STAGE_GPU_GBUFFER),
        DebugView::LightGrid => Some(STAGE_GPU_LIGHT_CULLING),
        DebugView::Bloom | DebugView::Glare => None,
        DebugView::Volumetrics => Some(STAGE_GPU_VOLUMETRICS),
        DebugView::Reflections | DebugView::ReflectionDelta | DebugView::EnvironmentSpecular => {
            Some(STAGE_GPU_REFLECTIONS)
        }
        DebugView::PlanarReflection => None,
        DebugView::ShadowMap | DebugView::PointShadowMap => Some(STAGE_GPU_SHADOW),
        DebugView::TaaColor | DebugView::TaaHistory => Some(STAGE_GPU_AA),
        DebugView::SmaaEdges | DebugView::SmaaBlend | DebugView::FxaaInput => Some(STAGE_GPU_AA),
        DebugView::Off => None,
    }
}

fn channel_name(channel: DebugChannel) -> &'static str {
    match channel {
        DebugChannel::Red => "red",
        DebugChannel::Green => "green",
        DebugChannel::Blue => "blue",
        DebugChannel::Alpha => "alpha",
    }
}

fn channel_id(channel: DebugChannel) -> String {
    format!("debug_pipeline_channel_{}", channel_name(channel))
}

fn channel_from_id(id: &str) -> Option<DebugChannel> {
    DebugChannel::ALL.into_iter().find(|channel| {
        id.strip_prefix("debug_pipeline_channel_")
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(channel_name(*channel)))
    })
}

fn heading(text: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("debug_pipeline_heading_{}", note_id(text)))
        .text(text)
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 13.0,
            weight: 600,
            ..Default::default()
        }))
}

fn note(text: &str) -> UiDocumentNode {
    note_with_id(&format!("debug_pipeline_note_{}", note_id(text)), text)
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

fn labelled_dropdown(label: &str, id: &str, options: &[String], selected: usize) -> UiDocumentNode {
    UiDocumentNode::new(format!("{id}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(38.0)
                .gap(6.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(UiLayout::default().width(LABEL_WIDTH))
                .text(label)
                .style(UiStyle::default().padding_text(label_text_style())),
        )
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    height: UiDimension::Length(38.0),
                    ..Default::default()
                })
                .widget(UiWidgetSpec::Dropdown {
                    options: options.to_vec(),
                    selected,
                    open: false,
                })
                .focusable()
                .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: UiTextWrap::NoWrap,
                    ..Default::default()
                })),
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

fn label_text_style() -> UiTextStyle {
    UiTextStyle {
        size: 12.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    }
}

fn tile_label_style() -> UiTextStyle {
    UiTextStyle {
        size: 10.0,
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

fn compact(value: f32) -> String {
    if (value - value.round()).abs() < 0.005 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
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

fn parse_index(value: &str) -> Option<usize> {
    value.parse().ok()
}

fn parse_f32(value: &str) -> Option<f32> {
    value.parse().ok()
}

fn parse_bool(value: &str) -> Option<bool> {
    value.parse().ok()
}

fn find(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_has_a_gpu_stage_or_is_explicitly_untimed() {
        for stage in DebugView::TILES {
            if matches!(
                stage,
                DebugView::Bloom | DebugView::Glare | DebugView::PlanarReflection
            ) {
                assert!(gpu_stage_index(stage).is_none());
            } else {
                assert!(gpu_stage_index(stage).is_some(), "{}", stage.label());
            }
        }
    }

    #[test]
    fn tile_ids_are_stable_and_unique() {
        let mut ids = DebugView::TILES
            .iter()
            .enumerate()
            .map(|(index, _)| format!("debug_pipeline_tile_{index}_image"))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DebugView::TILES.len());
    }

    #[test]
    fn note_ids_are_unique_for_distinct_text() {
        assert_ne!(note_id("Live tiles"), note_id("Exposure curves"));
    }

    #[test]
    fn channel_ids_round_trip() {
        for channel in DebugChannel::ALL {
            assert_eq!(channel_from_id(&channel_id(channel)), Some(channel));
        }
        assert_eq!(
            channel_from_id("debug_pipeline_channel_red"),
            Some(DebugChannel::Red)
        );
        assert_eq!(channel_from_id("debug_pipeline_view"), None);
    }

    #[test]
    fn clicking_a_stage_tile_toggles_the_fullscreen_view() {
        let mut world = World::new();
        world.insert_resource(crate::state::DebugUiState::new(
            winit::keyboard::KeyCode::F1,
        ));
        world.insert_resource(RenderSettings::default());
        crate::handle_debug_message_world(DebugMessage::ShowDebugUi, &mut world);
        if let Some(mut state) = world.get_resource_mut::<crate::state::DebugUiState>() {
            state.next_visible = true;
            state.next_panels = [false; crate::state::PANEL_COUNT];
            state.next_panels[PanelId::Pipeline.index()] = true;
        }
        let (root, panel) = super::super::build_document(&mut world).expect("document");
        super::super::sync_windows(&mut world);
        super::super::set_visible(&mut world, root, true);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let entity = find(&world, "debug_pipeline_tile_1_image").expect("depth tile");
        let rect = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|computed| computed.rect)
            })
            .expect("tile rect");
        let pointer = ignit_ui::UiPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
        click(&mut world, &mut text, pointer);
        super::super::handle_events(&mut world, panel);

        // A refresh must not push a stale dropdown selection back into the
        // settings.
        refresh(&mut world);
        let settings = world
            .get_resource::<RenderSettings>()
            .map(|settings| *settings)
            .expect("render settings");
        assert_eq!(settings.debug_view, DebugView::Depth);

        click(&mut world, &mut text, pointer);
        super::super::handle_events(&mut world, panel);
        let settings = world
            .get_resource::<RenderSettings>()
            .map(|settings| *settings)
            .expect("render settings");
        assert_eq!(settings.debug_view, DebugView::Off);
    }

    fn click(
        world: &mut World,
        text: &mut ignit_ui::UiFallbackTextMeasure,
        pointer: ignit_ui::UiPoint,
    ) {
        world.insert_resource(ignit_ui::UiInputState {
            pointer,
            primary_down: true,
            primary_pressed: true,
            ..Default::default()
        });
        ignit_ui::update(world, text);
        let mut input = world
            .get_resource::<ignit_ui::UiInputState>()
            .expect("input")
            .clone();
        input.primary_down = false;
        input.primary_pressed = false;
        input.primary_released = true;
        world.insert_resource(input);
        ignit_ui::update(world, text);
    }
}
