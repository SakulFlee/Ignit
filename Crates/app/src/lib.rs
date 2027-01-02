//! Application runtime, schedules, render settings, overlays, and resource
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/concepts/schedules.html>
//!
//! realization for Ignit.
//!
//! `ignit_app` drives an ECS world from a winit event loop. Applications
//! implement [`Module`] and hand it to [`App::liftoff`] or
//! [`ModuleRuntime::liftoff`], which builds the core and game schedules, runs
//! the UI phase, realizes scene resources, and records render layers.
//!
//! ## Runtime and frame ordering
//!
//! On startup [`ModuleRuntime::liftoff`] inserts the built-in ECS resources
//! (`DeltaTime`, `TotalTime`, `FrameCounter`, `InputSnapshot`, camera settings,
//! `Events<CameraCommand>`, and the camera store), waits for an [`AppContext`],
//! creates the renderer, and calls [`Module::setup`]. Systems returned from
//! setup are added to the game schedule; [`Module::register_overlays`] collects
//! [`LayerRenderer`]s; [`Module::ui_systems`] populates the [`UiSchedule`].
//!
//! Each update runs in this order:
//!
//! 1. Tick the frame [`Timer`], publish `FpsStats`, and write `DeltaTime`.
//! 2. Clear `InputCapture` and call [`LayerRenderer::process_events`] on every
//!    registered overlay so panels can claim pointer, wheel, and text input.
//! 3. Poll gamepads when configured.
//! 4. Run the core schedule from [`make_core_schedule`]: accumulated time,
//!    frame counter, and the dynamic sky system.
//! 5. Run the [`UiSchedule`] with `&mut World` (reconcile, layout, hit-testing,
//!    focus, events, and draw-list construction).
//! 6. Apply deferred touch and wheel events, mask captured input, and snapshot
//!    input into the ECS world.
//! 7. Poll the glTF importer.
//! 8. Run the game schedule with the current `TotalTime` so interval systems
//!    are throttled, then process accumulated engine events.
//!
//! Each redraw applies pending [`CameraCommand`]s, applies docked scene
//! viewport state, and realizes ECS cameras, lights, environment, and models
//! into GPU resources. It then advances animation and CPU skinning, staggers
//! shadow updates, culls instances, snapshots the render scene, records
//! [`ComputeWorkload`]s before the scene passes, and renders overlays.
//!
//! ## Schedules
//!
//! There are three schedules:
//!
//! - Core ([`make_core_schedule`]): engine bookkeeping that must run before the
//!   UI phase and gameplay.
//! - UI phase ([`UiSchedule`]): a sequential `&mut World` pass between the core
//!   and game schedules; systems are [`UiSystem`]s and run in registration
//!   order without parallel batching.
//! - Game ([`Schedule`]): systems returned by modules, registered in order and
//!   conflict-batched by `ignit_ecs`; interval systems use `TotalTime` via
//!   `run_with_time`.
//!
//! ## Render settings
//!
//! [`AppSettings`] supplies startup window, pacing, rendering, and platform
//! options. During module setup the runtime inserts a [`RenderSettings`] ECS
//! resource initialized from those startup values (unless the module already
//! inserted one). [`RenderSettings`] is the live control surface shared with
//! the debug UI; changes such as render scale, VSync, frame cap, anti-aliasing,
//! debug views, tonemapping, bloom, and reflections are applied before the next
//! redraw. 2D, text, and UI overlays always render at native surface
//! resolution.
//!
//! ## Overlays and the layer-renderer boundary
//!
//! [`RenderLayer`] fixes the conceptual order from skybox through debug, and
//! [`LayerRenderer`] is the boundary a module implements to draw into the
//! frame. The runtime sorts registered renderers by layer and calls each
//! according to its [`OverlaySubmission`] mode:
//!
//! - [`OverlaySubmission::MainEncoder`]: records into the shared scene command
//!   encoder before the scene submission.
//! - [`OverlaySubmission::MainSubmit`]: records separate command buffers merged
//!   into the scene submission so the frame keeps one `queue.submit`.
//! - [`OverlaySubmission::Owned`]: submits its own work after the scene
//!   submission.
//!
//! Overlays receive a [`RenderOverlayContext`] with the target view, camera
//! buffer, optional shared encoder, read-only ECS access, screen size, optional
//! depth view, and optional inset scene viewport. [`RenderOverlayResource`]
//! stores renderers inside the ECS, while the runtime keeps its own list so
//! event processing can borrow the world mutably.
//!
//! ## Resource realization
//!
//! ECS components act as descriptors with dirty flags. Before rendering,
//! [`realize_cameras`], [`realize_lights`], [`realize_environment`], and
//! [`realize_models`] synchronize them into GPU stores and caches, and
//! [`sys_animate`] advances animation and CPU skinning. Camera changes flow
//! through [`CameraCommand`] events and [`apply_camera_commands`], which update
//! existing components and mark cameras dirty without recreating entities or
//! GPU resources. Shadow updates are budgeted by
//! [`systems::stagger::sys_stagger_shadow_updates`], and view-frustum culling
//! runs via [`sys_frustum_cull`].
//!
//! # Example
//!
//! ```no_run
//! use ignit_app::{App, AppSettings, Module};
//! use ignit_ecs::{System, World};
//! use wgpu::{Device, Queue};
//!
//! struct Game;
//!
//! impl Module for Game {
//!     fn setup(
//!         &self,
//!         _world: &mut World,
//!         _device: &Device,
//!         _queue: &Queue,
//!     ) -> Vec<Box<dyn System>> {
//!         Vec::new()
//!     }
//! }
//!
//! # fn main() -> Result<(), winit::error::EventLoopError> {
//! let event_loop = winit::event_loop::EventLoop::builder().build()?;
//! App::new()
//!     .add_module(Game)
//!     .liftoff(event_loop, AppSettings::default())
//! # }
//! ```
mod render_settings;
pub use render_settings::*;

mod scene_2d;
pub use ignit_2d::{Scene2DBatch, Scene2DStats, Scene2DViewport};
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

/// Optional key used by the freeze-frustum toggle.
///
/// Set by the debug render module during setup and read by the runtime's
/// redraw path.
#[derive(Debug, Clone)]
pub struct FreezeKeyConfig {
    /// Key that toggles the frozen frustum capture, if configured.
    pub key: Option<winit::keyboard::KeyCode>,
    /// Modifier keys that must be held together with [`Self::key`].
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
