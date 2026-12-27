//! In-game debug overlay for Ignit: performance timings, an ECS inspector, a
//! log console, rendering controls, animation controls, a pipeline overview,
//! audio diagnostics with waveform/spectrogram previews, and light-camera views.
//!
//! Add [`DebugUiModule`] to your app and press its toggle key (F1 by default) to
//! show or hide the panels. Debug overlay categories are registered in the
//! searchable quick settings menu opened with the physical backquote key or
//! controller `L1+R1`.
//!
//! ```
//! use ignit_app::App;
//! use ignit_debug_ui::DebugUiModule;
//!
//! let app = App::new().add_module(DebugUiModule::new());
//! # drop(app);
//! ```
//!
//! # Structure
//!
//! - [`DebugUiModule`] (re-exported from [`next`]) installs the ECS-native
//!   debug document, the toggle and panel shortcut systems, the cursor-sync
//!   system, timing-history configuration, and the optional light-camera
//!   system. It requires `UiRenderModule` and is a no-op in release builds
//!   unless built with [`DebugUiModule::allow_in_release`].
//! - [`next`] builds the debug overlay document. Its private submodules provide
//!   the individual Performance, ECS, Console, Rendering, Animation, Pipeline,
//!   and Audio panel views. [`EDITOR_PANEL_IDS`] lists their dockable window
//!   IDs in toolbar order so editors can adopt the windows into their own dock.
//! - [`state`] holds [`DebugUiState`] and [`DebugMessage`], the per-panel
//!   visibility, selection, graph, filter, and edit state plus the message enum
//!   the panels dispatch. Panels are pure functions of the ECS world and the
//!   debug state, so they always reflect live data and there is no snapshot to
//!   keep in sync.
//! - [`panels`] contains shared panel helpers, including the component edit
//!   path in [`panels::edit`] that applies typed field text back into ECS
//!   components and marks realization dirty flags.
//! - [`editable`] exposes the type-erased field-editing bridge built on
//!   `ignit_ecs_bridge`'s editable-field registry.
//! - [`light_camera`] drives the debug camera that views the scene from a
//!   light entity's point of view.
//!
//! Panel visibility is kept in two independent sets: the legacy `panels` and
//! `visible` flags, and the overlay's `next_panels` and `next_visible` flags.
//! The overlay starts with only the Performance panel open; plain F1–F8/F10
//! shortcuts toggle the overlay and individual panels, with F8 opening the
//! shortcut help window.

pub mod editable;
pub mod light_camera;
pub mod next;
pub mod panels;
mod quick_settings;
pub mod state;

use std::any::TypeId;

use ignit_app::input::InputButton;
use ignit_app::{CameraControlSettings, RenderSettings};
use ignit_camera::ProjectionMode;
use ignit_debug_render::DebugToggleState;
use ignit_ecs::{ComponentAccess, Entity, Res, ResMut, System, World};
use ignit_ecs_bridge::{
    ActiveCamera, AnimationClips, AnimationPlayer, CameraDescriptor, CameraDirty, CloudSettings,
    CursorGrabState, DebugSelectedEntity, EngineEvent, EngineEvents, InputModifiers, InputSnapshot,
    PerformanceLogConfig, ShadowSettings, SkeletonComponent, SkyClock, TimingsHistoryConfig,
    VolumetricSettings,
};
use ignit_ui::{UiDockState, UiId};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::panels::edit;
use crate::state::{DebugMessage, DebugUiState, MAX_GRAPH_WINDOW_SECS, PanelId};

pub use next::{DebugUiModule, EDITOR_PANEL_IDS};

struct DebugUiCursorSync {
    access: ComponentAccess,
    last_visible: Option<bool>,
    restore_grab: Option<bool>,
}

impl DebugUiCursorSync {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<DebugUiState>()
                .writes::<CursorGrabState>()
                .writes::<EngineEvents>(),
            last_visible: None,
            restore_grab: None,
        }
    }

    fn set_cursor(world: &World, grabbed: bool) {
        if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
            state.0 = grabbed;
        }
        if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
            events.0.push(EngineEvent::CursorGrabbed(grabbed));
            events.0.push(EngineEvent::CursorVisible(!grabbed));
        }
    }
}

impl System for DebugUiCursorSync {
    fn name(&self) -> &str {
        "debug_ui_cursor_sync"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut ignit_ecs::Commands) {
        let visible = world
            .get_resource::<DebugUiState>()
            .is_some_and(|state| state.visible || state.next_visible);

        if self.last_visible == Some(visible) {
            return;
        }
        self.last_visible = Some(visible);

        if visible {
            self.restore_grab = world.get_resource::<CursorGrabState>().map(|state| state.0);
            Self::set_cursor(world, false);
        } else if self.restore_grab.take().is_some_and(|grabbed| grabbed) {
            Self::set_cursor(world, true);
        }
    }
}

/// Shows or hides the whole overlay when the configured key is pressed.
///
/// Shortcut handler for the F1–F8 and F10 debug keys.
///
/// Plain debug keys must not fire while Shift/Ctrl/Alt/Super is held; debug
/// overlay categories live in the quick settings menu instead.
struct DebugUiToggleSystem {
    access: ComponentAccess,
}

impl DebugUiToggleSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new().writes::<DebugUiState>(),
        }
    }
}

impl System for DebugUiToggleSystem {
    fn name(&self) -> &str {
        "debug_ui_toggle"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut ignit_ecs::Commands) {
        const SHORTCUTS: [KeyCode; 9] = [
            KeyCode::F1,
            KeyCode::F2,
            KeyCode::F3,
            KeyCode::F4,
            KeyCode::F5,
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F10,
        ];

        let Some(input) = world.get_resource::<InputSnapshot>() else {
            return;
        };
        let modifiers = world
            .get_resource::<InputModifiers>()
            .map(|modifiers| modifiers.0)
            .unwrap_or_default();
        let Some(mut ui) = world.get_resource_mut::<DebugUiState>() else {
            return;
        };

        for (index, default_key) in SHORTCUTS.into_iter().enumerate() {
            let key = if index == 0 {
                ui.next_toggle_key
            } else {
                default_key
            };
            let pressed = input
                .0
                .button_state_any(&InputButton::Keyboard(PhysicalKey::Code(key)))
                .map(|(_, pressed)| pressed)
                .unwrap_or(false);

            if pressed && !ui.shortcut_was_pressed(index) && modifiers.is_empty() {
                apply_debug_shortcut(&mut ui, index);
            }

            ui.set_shortcut_was_pressed(index, pressed);
        }
    }
}

fn apply_debug_shortcut(ui: &mut DebugUiState, index: usize) {
    const PANELS: [Option<PanelId>; 9] = [
        None,
        Some(PanelId::Performance),
        Some(PanelId::Ecs),
        Some(PanelId::Console),
        Some(PanelId::Rendering),
        Some(PanelId::Animation),
        Some(PanelId::Pipeline),
        None,
        Some(PanelId::Audio),
    ];

    if index == 0 {
        ui.toggle_next_visibility();
        ignit_core::logging::debug!(
            "debug UI {}",
            if ui.next_visible { "shown" } else { "hidden" }
        );
    } else if index == 7 {
        if !ui.next_visible {
            ui.next_visible = true;
        }
        ui.toggle_help();
    } else if let Some(panel) = PANELS.get(index).copied().flatten() {
        if !ui.next_visible {
            ui.next_visible = true;
            if !ui.is_next_panel_visible(panel) {
                ui.apply(&DebugMessage::ToggleNextPanel(panel));
            }
        } else {
            ui.apply(&DebugMessage::ToggleNextPanel(panel));
        }
    }
}

/// Keeps the frame-timing history config in sync with the Performance panel.
///
/// The history is retained whenever the debug overlay is visible. On a large
/// display only the Performance window needs it, but the same overlay can switch
/// to the tabbed layout when the viewport shrinks, and that layout shows
/// Performance from a tab without touching the per-panel visibility flags.
///
/// Retain the longest selectable window so shrinking the graph window can use
/// data that was already recorded, and widening it does not wait for history to
/// refill. `FrameTimings::HISTORY_LEN` still bounds the allocation.
pub fn sys_sync_timings_history(
    state: Res<DebugUiState>,
    mut config: ResMut<TimingsHistoryConfig>,
) {
    config.enabled = state.visible || state.next_visible;
    config.window_secs = MAX_GRAPH_WINDOW_SECS as f64;
}

/// Registers the debug panels with the runtime.
///
/// Debug-only: in a release build the module does nothing, so a shipped game
pub(crate) fn handle_debug_message_world(message: DebugMessage, world: &mut World) {
    if let DebugMessage::ApplyField(ref key) = message {
        let Some(input) = world
            .get_resource::<DebugUiState>()
            .and_then(|state| state.field_buffers.get(key).cloned())
        else {
            // Nothing was typed: `set` on an untouched field is a no-op.
            // Applying the empty fallback used to clear string fields.
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                state.last_error = None;
            }
            return;
        };

        let result = edit::apply_edit(world, key, &input);
        let failure = result.as_ref().err().cloned();

        if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
            state.last_error = failure;
            // Drop the buffer so the field falls back to the component's value.
            state.field_buffers.remove(key);
            state.dirty = true;
        }

        match result {
            Ok(()) => ignit_core::logging::debug!(
                "debug UI: applied field on entity {}",
                key.entity.index
            ),
            Err(error) => ignit_core::logging::warn!("debug UI edit failed: {error}"),
        }

        return;
    }

    if matches!(message, DebugMessage::ClearLog) {
        ignit_core::logging::clear_log_buffer();
    }

    if let DebugMessage::SelectEntity(entity) = &message
        && let Some(mut selected) = world.get_resource_mut::<DebugSelectedEntity>()
    {
        selected.0 = *entity;
    }

    if let DebugMessage::SelectAnimationEntity(entity) = &message {
        select_animation_entity(world, *entity);
    }

    match message {
        DebugMessage::SetNumericField(key, value) => {
            let input = format!("{value}");
            let result = edit::apply_edit(world, &key, &input);
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                if result.is_ok() {
                    // Clear the text buffer so the field falls back to the
                    // slider's current value.
                    state.field_buffers.remove(&key);
                    state.last_error = None;
                } else {
                    state.last_error = result.err();
                }
                state.dirty = true;
            }
            return;
        }
        DebugMessage::AddModelInstance(entity) => {
            edit::add_model_instance(world, entity);
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                state.dirty = true;
            }
            return;
        }
        DebugMessage::RemoveModelInstance { entity, ulid } => {
            edit::remove_model_instance(world, entity, ulid);
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                state.dirty = true;
            }
            return;
        }
        DebugMessage::DespawnEntity(entity) => {
            let result = edit::despawn_entity(world, entity);
            if let Some(mut selected) = world.get_resource_mut::<DebugSelectedEntity>()
                && selected.0 == Some(entity)
            {
                selected.0 = None;
            }
            if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
                match &result {
                    Ok(()) => {
                        if state.selected == Some(entity) {
                            state.selected = None;
                        }
                        state.expanded.remove(&entity);
                        state.field_buffers.retain(|key, _| key.entity != entity);
                        state.last_error = None;
                    }
                    Err(error) => {
                        state.last_error = Some(error.clone());
                    }
                }
                state.dirty = true;
            }
            return;
        }
        DebugMessage::SetAntiAliasing(mode) => {
            let mut settings = world
                .get_resource::<RenderSettings>()
                .map(|settings| *settings)
                .unwrap_or_default();
            settings.anti_aliasing = mode;
            world.insert_resource(settings);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetDebugView(view) => {
            update_render_settings(world, |settings| settings.debug_view = view);
            return;
        }
        DebugMessage::SetDebugChannel { channel, enabled } => {
            update_render_settings(world, |settings| {
                settings.debug_channels = settings.debug_channels.with(channel, enabled);
            });
            return;
        }
        DebugMessage::SetDebugExposure(exposure) => {
            update_render_settings(world, |settings| {
                settings.debug_exposure = exposure.clamp(0.0, 4.0);
            });
            return;
        }
        DebugMessage::SetDebugBloomMip(mip) => {
            update_render_settings(world, |settings| settings.debug_bloom_mip = mip);
            return;
        }
        DebugMessage::SetDebugVolumeSlice(slice) => {
            update_render_settings(world, |settings| settings.debug_volume_slice = slice);
            return;
        }
        DebugMessage::SetDebugPointFace(face) => {
            update_render_settings(world, |settings| settings.debug_point_face = face);
            return;
        }
        DebugMessage::SetLightCamera(light) => {
            crate::light_camera::set_light(world, light);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetSmaaQuality(quality) => {
            let mut settings = world
                .get_resource::<RenderSettings>()
                .map(|settings| *settings)
                .unwrap_or_default();
            settings.smaa_quality = quality;
            world.insert_resource(settings);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetRenderScale(scale) => {
            update_render_settings(world, |settings| {
                settings.render_scale =
                    scale.clamp(settings.min_render_scale, settings.max_render_scale);
                settings.adaptive_render_scale = false;
            });
            return;
        }
        DebugMessage::SetRenderScalePercent(percent) => {
            update_render_settings(world, |settings| {
                settings.render_scale = (percent as f32 / 100.0)
                    .clamp(settings.min_render_scale, settings.max_render_scale);
                settings.adaptive_render_scale = false;
            });
            return;
        }
        DebugMessage::SetAdaptiveRenderScale(enabled) => {
            update_render_settings(world, |settings| settings.adaptive_render_scale = enabled);
            return;
        }
        DebugMessage::SetPerformanceTargetFps(fps) => {
            update_render_settings(world, |settings| settings.target_fps = fps.clamp(1, 1000));
            return;
        }
        DebugMessage::SetFrameCapEnabled(enabled) => {
            update_render_settings(world, |settings| {
                settings.fps_limit = if enabled {
                    Some(settings.fps_limit.unwrap_or(settings.target_fps.max(1)))
                } else {
                    None
                };
            });
            return;
        }
        DebugMessage::SetFrameCapFps(fps) => {
            update_render_settings(world, |settings| {
                settings.fps_limit = Some(fps.clamp(1, 1000))
            });
            return;
        }
        DebugMessage::SetVsync(enabled) => {
            update_render_settings(world, |settings| settings.vsync_enabled = enabled);
            return;
        }
        DebugMessage::SetExposure(exposure) => {
            update_render_settings(world, |settings| settings.exposure = exposure.max(0.0));
            return;
        }
        DebugMessage::SetBloomEnabled(enabled) => {
            update_render_settings(world, |settings| settings.bloom_enabled = enabled);
            return;
        }
        DebugMessage::SetDeferredEnabled(enabled) => {
            update_render_settings(world, |settings| settings.deferred_enabled = enabled);
            return;
        }
        DebugMessage::SetReflectionsEnabled(enabled) => {
            update_render_settings(world, |settings| settings.reflections_enabled = enabled);
            return;
        }
        DebugMessage::SetReflectionIntensity(intensity) => {
            update_render_settings(world, |settings| {
                settings.reflection_intensity = intensity.max(0.0)
            });
            return;
        }
        DebugMessage::SetDither(enabled) => {
            update_render_settings(world, |settings| settings.dither = enabled);
            return;
        }
        DebugMessage::SetPerformanceLogging(enabled) => {
            let mut config = world
                .get_resource::<PerformanceLogConfig>()
                .map(|config| *config)
                .unwrap_or_default();
            config.console = enabled;
            world.insert_resource(config);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetPerformanceCsv(enabled) => {
            let mut config = world
                .get_resource::<PerformanceLogConfig>()
                .map(|config| *config)
                .unwrap_or_default();
            config.csv = enabled;
            world.insert_resource(config);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetDebugOverlay(enabled) => {
            update_debug_settings(world, |settings| settings.enabled = enabled);
            return;
        }
        DebugMessage::SetDebugBounds(bounds) => {
            update_debug_settings(world, |settings| settings.bounds = bounds);
            return;
        }
        DebugMessage::SetDebugFrustum(enabled) => {
            update_debug_settings(world, |settings| settings.frustum = enabled);
            return;
        }
        DebugMessage::SetDebugLights(enabled) => {
            update_debug_settings(world, |settings| settings.lights = enabled);
            return;
        }
        DebugMessage::SetDebugWireframe(enabled) => {
            update_debug_settings(world, |settings| settings.wireframe = enabled);
            return;
        }
        DebugMessage::SetDebugGridAxes(enabled) => {
            update_debug_settings(world, |settings| settings.grid_axes = enabled);
            return;
        }
        DebugMessage::SetDebugShadowFrusta(enabled) => {
            update_debug_settings(world, |settings| settings.shadow_frusta = enabled);
            return;
        }
        DebugMessage::SetDebugSelection(enabled) => {
            update_debug_settings(world, |settings| settings.selection = enabled);
            return;
        }
        DebugMessage::SetDebugShadowLayer(layer) => {
            update_render_settings(world, |settings| settings.debug_shadow_layer = layer);
            return;
        }
        DebugMessage::SetShadowPcf(pcf) => {
            if let Some(mut settings) = world.get_resource_mut::<ShadowSettings>() {
                settings.pcf = pcf;
            }
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetSkyHours(hours) => {
            if let Some(mut clock) = world.get_resource_mut::<SkyClock>() {
                clock.hours = hours.rem_euclid(24.0);
            }
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetSkyAzimuth(azimuth) => {
            if let Some(mut clock) = world.get_resource_mut::<SkyClock>() {
                clock.azimuth = azimuth.clamp(-std::f32::consts::PI, std::f32::consts::PI);
            }
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetSkySpeed(speed) => {
            if let Some(mut clock) = world.get_resource_mut::<SkyClock>() {
                clock.speed = speed.clamp(0.0, 4.0);
            }
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetSkyPaused(paused) => {
            if let Some(mut clock) = world.get_resource_mut::<SkyClock>() {
                clock.paused = paused;
            }
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetAnimationSkinning { entity, mode } => {
            update_animation_player(world, entity, |player| player.skinning = mode);
            return;
        }
        DebugMessage::SetDebugBones(enabled) => {
            update_debug_settings(world, |settings| settings.bones = enabled);
            return;
        }
        DebugMessage::SetDebugWeights(enabled) => {
            update_debug_settings(world, |settings| settings.weights = enabled);
            return;
        }
        DebugMessage::SetAnimationWeightJoint { entity, joint } => {
            select_weight_joint(world, entity, &joint);
            return;
        }
        DebugMessage::SetBloomThreshold(threshold) => {
            update_render_settings(world, |settings| {
                settings.bloom_threshold = threshold.max(0.0)
            });
            return;
        }
        DebugMessage::SetBloomIntensity(intensity) => {
            update_render_settings(world, |settings| {
                settings.bloom_intensity = intensity.max(0.0)
            });
            return;
        }
        DebugMessage::SetContrast(contrast) => {
            update_render_settings(world, |settings| settings.contrast = contrast.max(0.0));
            return;
        }
        DebugMessage::SetLightGlare(enabled) => {
            update_render_settings(world, |settings| settings.light_glare = enabled);
            return;
        }
        DebugMessage::SetGlareStars(enabled) => {
            update_render_settings(world, |settings| settings.glare_stars = enabled);
            return;
        }
        DebugMessage::SetGlareArms(arms) => {
            update_render_settings(world, |settings| {
                settings.glare_star_arms = arms.clamp(2, 8)
            });
            return;
        }
        DebugMessage::SetGlareStarInner(value) => {
            update_render_settings(world, |settings| settings.glare_star_inner = value.max(0.0));
            return;
        }
        DebugMessage::SetGlareStarOuter(value) => {
            update_render_settings(world, |settings| settings.glare_star_outer = value.max(0.0));
            return;
        }
        DebugMessage::SetGlareStarLength(value) => {
            update_render_settings(world, |settings| {
                settings.glare_star_length = value.clamp(1.0, 12.0)
            });
            return;
        }
        DebugMessage::SetProjection(projection) => {
            apply_projection(world, projection);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetOrthoForwardMode(mode) => {
            let mut settings = world
                .get_resource::<CameraControlSettings>()
                .map(|settings| *settings)
                .unwrap_or_default();
            settings.orthographic_forward = mode;
            world.insert_resource(settings);
            mark_debug_dirty(world);
            return;
        }
        DebugMessage::SetVolumetricsEnabled(enabled) => {
            update_volumetrics(world, |settings| settings.enabled = enabled);
            return;
        }
        DebugMessage::SetVolumetricDensity(density) => {
            update_volumetrics(world, |settings| settings.density = density.max(0.0));
            return;
        }
        DebugMessage::SetVolumetricHeightBase(height) => {
            update_volumetrics(world, |settings| settings.height_base = height);
            return;
        }
        DebugMessage::SetVolumetricHeightDensity(density) => {
            update_volumetrics(world, |settings| {
                settings.height_density = density.max(0.0);
            });
            return;
        }
        DebugMessage::SetVolumetricHeightFalloff(falloff) => {
            update_volumetrics(world, |settings| {
                settings.height_falloff = falloff.max(0.0);
            });
            return;
        }
        DebugMessage::SetVolumetricScattering(scattering) => {
            update_volumetrics(world, |settings| {
                settings.scattering = scattering.max(0.0);
            });
            return;
        }
        DebugMessage::SetVolumetricExtinction(extinction) => {
            update_volumetrics(world, |settings| {
                settings.extinction = extinction.max(0.0);
            });
            return;
        }
        DebugMessage::SetVolumetricEnvironmentIntensity(intensity) => {
            update_volumetrics(world, |settings| {
                settings.environment_intensity = intensity.max(0.0);
            });
            return;
        }
        DebugMessage::SetVolumetricAnisotropy(anisotropy) => {
            update_volumetrics(world, |settings| {
                settings.anisotropy = anisotropy.clamp(-0.95, 0.95);
            });
            return;
        }
        DebugMessage::SetVolumetricMaxDistance(distance) => {
            update_volumetrics(world, |settings| {
                settings.max_distance = distance.max(0.1);
            });
            return;
        }
        DebugMessage::SetVolumetricTemporalHistory(enabled) => {
            update_volumetrics(world, |settings| settings.temporal_history = enabled);
            return;
        }
        DebugMessage::SetVolumetricQuality(quality) => {
            update_volumetrics(world, |settings| settings.quality = quality);
            return;
        }
        DebugMessage::SetCloudMode(mode) => {
            update_clouds(world, |settings| settings.mode = mode);
            return;
        }
        DebugMessage::SetCloudCoverage(coverage) => {
            update_clouds(world, |settings| {
                settings.layer.coverage = coverage.clamp(0.0, 1.0);
            });
            return;
        }
        DebugMessage::SetCloudSoftness(softness) => {
            update_clouds(world, |settings| {
                settings.layer.softness = softness.clamp(0.0, 1.0);
            });
            return;
        }
        DebugMessage::SetCloudDensity(density) => {
            update_clouds(world, |settings| {
                settings.layer.density = density.clamp(0.0, 1.0);
            });
            return;
        }
        DebugMessage::SetCloudCellSize(cell) => {
            update_clouds(world, |settings| {
                settings.layer.scale = 1.0 / cell.max(1.0);
            });
            return;
        }
        DebugMessage::SetCloudAltitude(altitude) => {
            update_clouds(world, |settings| settings.layer.altitude = altitude);
            return;
        }
        DebugMessage::SetCloudThickness(thickness) => {
            update_clouds(world, |settings| {
                settings.layer.thickness = thickness.clamp(1.0, 4000.0);
            });
            return;
        }
        DebugMessage::SetCloudDetail(detail) => {
            update_clouds(world, |settings| {
                settings.layer.detail = detail.clamp(0.0, 1.0);
            });
            return;
        }
        DebugMessage::SetCloudSunStrength(strength) => {
            update_clouds(world, |settings| {
                settings.layer.sun_strength = strength.clamp(0.0, 4.0);
            });
            return;
        }
        DebugMessage::SetCloudQuality(quality) => {
            update_clouds(world, |settings| settings.quality = quality);
            return;
        }
        DebugMessage::SetCloudTemporalHistory(enabled) => {
            update_clouds(world, |settings| settings.temporal_history = enabled);
            return;
        }
        DebugMessage::SetCloudShadowStrength(strength) => {
            update_clouds(world, |settings| {
                settings.shadow_strength = strength.clamp(0.0, 1.0);
            });
            return;
        }
        DebugMessage::SetCloudWindSpeed(speed) => {
            update_clouds(world, |settings| {
                settings.layer.wind_speed = speed.clamp(0.0, 1000.0);
            });
            return;
        }
        DebugMessage::SetCloudWindDirection(direction) => {
            update_clouds(world, |settings| {
                settings.layer.wind_direction = direction;
            });
            return;
        }
        DebugMessage::SetAnimationPlaying { entity, playing } => {
            update_animation_player(world, entity, |player| {
                if playing {
                    player.play();
                } else {
                    player.pause();
                }
            });
            return;
        }
        DebugMessage::SetAnimationLooping { entity, looping } => {
            update_animation_player(world, entity, |player| player.looping = looping);
            return;
        }
        DebugMessage::SetAnimationSpeed { entity, speed } => {
            update_animation_player(world, entity, |player| {
                player.speed = speed.clamp(0.0, 16.0);
            });
            return;
        }
        DebugMessage::SetAnimationTime { entity, time } => {
            update_animation_player(world, entity, |player| {
                player.time = time.clamp(0.0, player.clip.duration.max(0.0));
            });
            return;
        }
        DebugMessage::PlayAnimationClip { entity, clip } => {
            play_animation_clip(world, entity, &clip);
            return;
        }
        _ => {}
    }

    if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
        state.apply(&message);
    }
    sync_docked_panel(world, &message);
}

/// Removes a docked panel window when its own close button hides it.
///
/// The floating-window visibility path is ignored for docked windows, so
/// without this the panel's close button only flips its state flag and the
/// dock keeps showing the window.
fn sync_docked_panel(world: &mut World, message: &DebugMessage) {
    let panel = match message {
        DebugMessage::HideNextPanel(panel) | DebugMessage::ToggleNextPanel(panel) => *panel,
        _ => return,
    };
    let visible = world
        .get_resource::<DebugUiState>()
        .is_some_and(|state| state.is_next_panel_visible(panel));
    if visible {
        return;
    }
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let window = UiId::from(crate::next::panel_window_id(panel));
    if !dock.layout.contains(&window) {
        return;
    }
    let mut layout = dock.layout.clone();
    if layout.remove_window(&window) {
        dock.set_layout(layout);
    }
}

/// Crossfades one entity to an imported clip by name.
fn play_animation_clip(world: &mut World, entity: Entity, name: &str) {
    let clip = world
        .component_debug(TypeId::of::<AnimationClips>(), &entity)
        .and_then(|handle| {
            handle
                .as_any()
                .downcast_ref::<AnimationClips>()
                .and_then(|clips| clips.find(name))
        });

    if let Some(clip) = clip {
        update_animation_player(world, entity, |player| player.crossfade(clip, 0.25));
    }
}

/// Points weight debugging at `entity` and clears the joint that belonged to
/// the previous selection.
fn select_animation_entity(world: &mut World, entity: Option<Entity>) {
    update_debug_settings(world, |settings| {
        settings.weight_entity = entity;
        settings.weight_joint = None;
    });
}

/// Selects a skeleton joint by name for weight debugging.
fn select_weight_joint(world: &mut World, entity: Entity, name: &str) {
    let joint = world
        .get_component_store::<SkeletonComponent>()
        .and_then(|skeletons| {
            let index = skeletons.sparse.get(entity.index).copied().flatten()?;
            skeletons.components[index]
                .0
                .joints()
                .iter()
                .position(|candidate| candidate.name == name)
        });

    if let Some(joint) = joint {
        update_debug_settings(world, |settings| {
            settings.weight_entity = Some(entity);
            settings.weight_joint = Some(joint);
        });
    }
}

/// Mutates one entity's animation player and requests a panel rebuild.
fn update_animation_player(
    world: &mut World,
    entity: Entity,
    update: impl FnOnce(&mut AnimationPlayer),
) {
    {
        let Some(mut handle) = world.component_mut_any(TypeId::of::<AnimationPlayer>(), &entity)
        else {
            return;
        };
        let Some(player) = handle.as_any_mut().downcast_mut::<AnimationPlayer>() else {
            return;
        };
        update(player);
    }

    mark_debug_dirty(world);
}

/// Marks the debug panels dirty after a world-side control change.
fn mark_debug_dirty(world: &mut World) {
    if let Some(mut state) = world.get_resource_mut::<DebugUiState>() {
        state.dirty = true;
    }
}

/// Mutates the debug-render settings when the debug-render module is present.
fn update_debug_settings(
    world: &mut World,
    update: impl FnOnce(&mut ignit_debug_render::DebugRenderSettings),
) {
    let changed = if let Some(mut toggle) = world.get_resource_mut::<DebugToggleState>() {
        update(&mut toggle.settings);
        true
    } else {
        false
    };

    if changed {
        mark_debug_dirty(world);
    }
}

/// Mutates the render settings, creating defaults if the app had not inserted
/// the resource yet.
fn update_render_settings(world: &mut World, update: impl FnOnce(&mut RenderSettings)) {
    let mut settings = world
        .get_resource::<RenderSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    update(&mut settings);
    world.insert_resource(settings);
    mark_debug_dirty(world);
}

/// Edits the cloud deck, inserting the resource if the app has not opted in.
fn update_clouds(world: &mut World, update: impl FnOnce(&mut CloudSettings)) {
    let mut settings = world
        .get_resource::<CloudSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    update(&mut settings);
    world.insert_resource(settings);
    mark_debug_dirty(world);
}

/// Mutates the volumetric settings, creating defaults if the app had not
/// inserted the resource yet.
fn update_volumetrics(world: &mut World, update: impl FnOnce(&mut VolumetricSettings)) {
    let mut settings = world
        .get_resource::<VolumetricSettings>()
        .map(|settings| *settings)
        .unwrap_or_default();
    update(&mut settings);
    world.insert_resource(settings);
    mark_debug_dirty(world);
}

/// Switches the active camera's projection and marks it for realization.
fn apply_projection(world: &mut World, projection: ProjectionMode) {
    let Some(active) = world.get_resource::<ActiveCamera>().map(|active| active.0) else {
        return;
    };

    let changed = world
        .component_mut_any(TypeId::of::<CameraDescriptor>(), &active)
        .and_then(|mut handle| {
            handle
                .as_any_mut()
                .downcast_mut::<CameraDescriptor>()
                .map(|camera| {
                    if camera.projection_mode == projection {
                        false
                    } else {
                        camera.projection_mode = projection;
                        true
                    }
                })
        })
        .unwrap_or(false);

    if changed {
        let _ = world.attach_component(&active, CameraDirty(true));
        ignit_core::logging::debug!(
            "debug UI: camera {} projection set to {projection}",
            active.index
        );
    }
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    fn state() -> DebugUiState {
        let mut state = DebugUiState::new(KeyCode::F1);
        state.next_panels = [false; crate::state::PANEL_COUNT];
        state
    }

    #[test]
    fn panel_shortcuts_open_and_toggle_their_window() {
        let mut state = state();

        apply_debug_shortcut(&mut state, 1);
        assert!(state.next_visible);
        assert!(state.is_next_panel_visible(PanelId::Performance));

        apply_debug_shortcut(&mut state, 1);
        assert!(!state.is_next_panel_visible(PanelId::Performance));

        apply_debug_shortcut(&mut state, 0);
        assert!(!state.next_visible);

        apply_debug_shortcut(&mut state, 1);
        assert!(state.next_visible);
        assert!(state.is_next_panel_visible(PanelId::Performance));
    }

    #[test]
    fn f1_preserves_the_current_panel_selection() {
        let mut state = state();
        apply_debug_shortcut(&mut state, 2);
        assert!(state.is_next_panel_visible(PanelId::Ecs));

        apply_debug_shortcut(&mut state, 0);
        apply_debug_shortcut(&mut state, 0);
        assert!(state.next_visible);
        assert!(state.is_next_panel_visible(PanelId::Ecs));
    }

    #[test]
    fn hiding_a_docked_panel_removes_its_window() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let window = UiId::from(EDITOR_PANEL_IDS[2]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = ignit_ui::UiDockLayout::new(ignit_ui::UiDockNode::tabs([window.clone()]));
        dock.host = Some("test_host".into());
        world.insert_resource(dock);
        let mut debug = state();
        debug.next_visible = true;
        debug.next_panels[PanelId::Rendering.index()] = true;
        world.insert_resource(debug);

        handle_debug_message_world(DebugMessage::HideNextPanel(PanelId::Rendering), &mut world);

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.layout.contains(&window));
        assert!(!dock.layout.has_viewport());
    }

    #[test]
    fn f8_opens_the_shortcut_help() {
        let mut state = state();
        apply_debug_shortcut(&mut state, 7);
        assert!(state.next_visible);
        assert!(state.help_visible);

        apply_debug_shortcut(&mut state, 7);
        assert!(!state.help_visible);
    }
}
