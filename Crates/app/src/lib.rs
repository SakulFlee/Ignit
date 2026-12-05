mod render_settings;
pub use render_settings::*;

mod scene_2d;
pub use ignit_2d::{Scene2DBatch, Scene2DStats};
pub use scene_2d::{Extract2DSystem, Scene2DModule};

mod settings;
pub use settings::*;

#[allow(dead_code)]
pub mod android_performance;

mod core_schedule;
pub use core_schedule::*;

pub use ignit_ecs::Schedule;

mod timer;
pub use timer::*;

mod frame_limiter;
pub use frame_limiter::FrameLimiter;

mod render_scale;
pub use render_scale::{
    AdaptiveRenderScale, MAX_RENDER_SCALE, MIN_RENDER_SCALE, effective_target_fps,
    scaled_resolution,
};

mod performance_csv;
pub use performance_csv::{PERFORMANCE_CSV_PATH, PERFORMANCE_METADATA_PATH};

mod performance_metadata;

mod context;
pub use context::*;

mod gpu_errors;
pub use gpu_errors::*;

mod state;
pub use state::*;

pub mod app;
pub use app::App;

mod camera_commands;
pub use camera_commands::{CameraCommand, apply_camera_commands};

pub mod module;
pub use module::Module;

pub mod module_runtime;
pub use module_runtime::ModuleRuntime;

pub mod render_layer;
pub use render_layer::{LayerConfig, RenderLayer};

pub mod ui_schedule;
pub use ui_schedule::{FunctionUiSystem, UiSchedule, UiSystem};

pub mod render_overlay;
pub use render_overlay::{
    LayerRenderer, OverlayRenderTimings, OverlaySubmission, RenderOverlayContext,
    RenderOverlayResource,
};

mod compute;
pub use compute::{ComputeWorkload, ComputeWorkloadContext, ComputeWorkloads};

mod touch_controls;
pub use touch_controls::{TouchControlsConfig, set_touch_controls, touch_controls};

#[cfg(all(feature = "gamepad_input_poll", target_os = "ios"))]
mod ios_gamepad;

/// Key used by the freeze-frustum toggle (default F4).
///
/// Set by [`DebugModule`](ignit_debug_render::DebugModule) during setup.
/// Read in [`ModuleRuntime::redraw`].
#[derive(Debug, Clone)]
pub struct FreezeKeyConfig {
    pub key: winit::keyboard::KeyCode,
    pub modifiers: winit::keyboard::ModifiersState,
}

pub mod systems;
pub use systems::{
    CameraControlSettings, CursorToggle, OrthographicForwardMode, realize_cameras,
    realize_environment, realize_lights, realize_models, sys_animate, sys_camera_controller,
    sys_frustum_cull, sys_ortho_dolly, sys_ortho_pan, sys_ortho_zoom, sys_touch_camera_controller,
};

pub use ignit_input as input;
pub use ignit_input::*;
