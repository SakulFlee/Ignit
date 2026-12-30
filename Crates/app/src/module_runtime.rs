//! Module-based runtime — replaces AppRuntime for ECS-native applications.
//!
//! Uses the `Module` trait instead of `App`. Multiple modules contribute
//! systems to a shared game schedule. The runtime manages core, game, and
//! realize schedules.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(all(
    feature = "gamepad_gilrs",
    not(any(target_os = "android", target_os = "ios"))
))]
use gilrs::Gilrs;
use ignit_core::logging::{self, debug, error, info, warn};
use ignit_ecs::Schedule;
use ignit_input::{GamepadButton, InputAxis, InputButton, InputEvent, InputState};
use wgpu::CurrentSurfaceTexture;
use wgpu::TextureViewDescriptor;
use winit::{
    application::ApplicationHandler,
    error::EventLoopError,
    event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{CursorGrabMode, WindowId},
};

use crate::camera_commands::{CameraCommand, apply_camera_commands};
use crate::performance_csv::{
    CaptureChanges, CaptureSnapshot, PERFORMANCE_CSV_PATH, PerformanceCsvRecorder,
    SurfaceStatusCounters, present_mode_name,
};
use crate::render_scale::{AdaptiveRenderScale, effective_target_fps, scaled_resolution};
use crate::{AppContext, AppSettings, AppState, FrameLimiter, Module, Timer, make_core_schedule};
use ignit_ecs_bridge::{
    ActiveCamera, AdapterResource, CameraDescriptor, CameraDirty, CameraStore, CursorGrabConfig,
    CursorGrabState, CursorIcon, CursorPosition, DeltaTime, DeviceResource, EngineEvent,
    EngineEvents, FpsStats, FrameCounter, FrameTimings, InputCapture, InputModifiers,
    InputSnapshot, PerformanceLogConfig, QueueResource, STAGE_BIND_MODELS, STAGE_CORE_SCHEDULE,
    STAGE_CULL_EXTRACT, STAGE_ENGINE_EVENTS, STAGE_FRAME_GAP, STAGE_FRAME_LIMITER,
    STAGE_GAME_SCHEDULE, STAGE_GPU_AA, STAGE_GPU_COMPLETE, STAGE_GPU_DEFERRED, STAGE_GPU_GBUFFER,
    STAGE_GPU_LIGHT_CULLING, STAGE_GPU_MODELS, STAGE_GPU_REFLECTIONS, STAGE_GPU_SCENE_TOTAL,
    STAGE_GPU_SHADOW, STAGE_GPU_SKYBOX, STAGE_GPU_TONEMAP, STAGE_GPU_TRANSPARENT,
    STAGE_GPU_VOLUMETRIC_ACCUMULATE, STAGE_GPU_VOLUMETRIC_COMPOSITE, STAGE_GPU_VOLUMETRIC_INJECT,
    STAGE_GPU_VOLUMETRIC_INTEGRATE, STAGE_GPU_VOLUMETRICS, STAGE_IMPORTER_POLL, STAGE_INPUT,
    STAGE_OVERLAY_LAYERS, STAGE_OVERLAY_MAIN, STAGE_PRESENT, STAGE_REALIZE, STAGE_REALIZE_CAMERAS,
    STAGE_REALIZE_ENV, STAGE_REALIZE_LIGHTS, STAGE_REALIZE_MODELS, STAGE_RENDER_TOTAL,
    STAGE_SCENE_ENCODE, STAGE_SCENE_SUBMIT, STAGE_STAGGER, STAGE_SURFACE_ACQ,
    STAGE_SURFACE_ACQUIRE, STAGE_SURFACE_LOCK, STAGE_SURFACE_VIEW, STAGE_TIMESTAMP_READBACK,
    STAGE_UI_EVENTS, STAGE_UPDATE, STAGE_VOLUMETRICS, SceneColorFormatResource,
    ScenePresentationMode, SceneTargetSurface, SceneViewport, ShadowCubeFaceCount, ShadowDebugData,
    ShadowLayerCount, ShadowSettings, SurfaceFormatResource, TIMING_STAGES, TimingsHistoryConfig,
    TotalTime, UiGamepadInput, VolumetricSettings, WindowEventQueue, WindowScaleFactor, WindowSize,
    gpu_stage_ms,
};
use ignit_renderer::GPU_TIMESTAMP_COUNT;

macro_rules! ctx_lock {
    ($ctx:ident) => {
        $ctx.lock().expect("Mutex failure")
    };
}

/// Physically apply a cursor grab to a window.
///
/// "Not supported" is expected on platforms without pointer constraints
/// (Android/iOS) and is downgraded to a debug log so routine focus
/// transitions don't spam errors; genuine grab failures still log a warning.
fn apply_cursor_grab(window: &winit::window::Window, mode: CursorGrabMode) {
    match window.set_cursor_grab(mode) {
        Ok(()) => {}
        Err(e @ winit::error::ExternalError::NotSupported(_)) => {
            debug!("Cursor grab ({mode:?}) is not supported on this platform: {e}");
        }
        Err(e) => warn!("Cursor grab ({mode:?}) failed: {e}"),
    }
}

/// Scratch buffer for the render frame's stage measurements.
///
/// Filled once per frame and handed to [`FrameTimings::record`], so recording
/// does not allocate. The stage order must match [`TIMING_STAGES`].
struct FrameStageScratch {
    durations: Vec<f64>,
}

impl FrameStageScratch {
    fn new() -> Self {
        Self {
            durations: vec![0.0; TIMING_STAGES.len()],
        }
    }

    fn set(&mut self, stage: usize, duration: std::time::Duration) {
        self.durations[stage] = duration.as_secs_f64() * 1000.0;
    }

    fn set_ms(&mut self, stage: usize, milliseconds: f64) {
        self.durations[stage] = milliseconds;
    }

    fn set_gpu(&mut self, gpu_ns: [f64; GPU_TIMESTAMP_COUNT]) {
        // gpu_ns: [shadow start, after shadow, after sky, after G-buffer,
        // after light culling, after deferred lighting, after forward models,
        // after transparent, after reflections, after volumetric inject,
        // after volumetric accumulate, after volumetric integrate, after
        // volumetric composite, after tonemap, after AA].
        //
        // A pair that is reversed or beyond the frame budget keeps the
        // previous stage value. The renderer rejects such samples before they
        // reach here, so this is only a guard for direct callers.
        const PAIRS: [(usize, usize, usize); 16] = [
            (STAGE_GPU_SHADOW, 1, 0),
            (STAGE_GPU_SKYBOX, 2, 1),
            (STAGE_GPU_GBUFFER, 3, 2),
            (STAGE_GPU_LIGHT_CULLING, 4, 3),
            (STAGE_GPU_DEFERRED, 5, 4),
            (STAGE_GPU_MODELS, 6, 5),
            (STAGE_GPU_TRANSPARENT, 7, 6),
            (STAGE_GPU_REFLECTIONS, 8, 7),
            (STAGE_GPU_SCENE_TOTAL, 8, 0),
            (STAGE_GPU_VOLUMETRIC_INJECT, 9, 8),
            (STAGE_GPU_VOLUMETRIC_ACCUMULATE, 10, 9),
            (STAGE_GPU_VOLUMETRIC_INTEGRATE, 11, 10),
            (STAGE_GPU_VOLUMETRIC_COMPOSITE, 12, 11),
            (STAGE_GPU_VOLUMETRICS, 12, 8),
            (STAGE_GPU_TONEMAP, 13, 12),
            (STAGE_GPU_AA, 14, 13),
        ];

        for (stage, end, begin) in PAIRS {
            if let Some(ms) = gpu_stage_ms(gpu_ns[begin], gpu_ns[end]) {
                self.durations[stage] = ms;
            }
        }
    }
}

/// CPU timings captured during `update()`, before the redraw that records
/// them. `update()` runs immediately before `redraw()` in the same event.
#[derive(Debug, Clone, Copy, Default)]
struct UpdateTimings {
    total_ms: f64,
    ui_events_ms: f64,
    ui_schedule_ms: f64,
    input_ms: f64,
    core_schedule_ms: f64,
    importer_poll_ms: f64,
    game_schedule_ms: f64,
    engine_events_ms: f64,
}

/// Per-overlay detail, only populated when `IGNIT_PERF_DETAIL` is enabled.
#[derive(Debug, Clone, Default)]
struct OverlayTiming {
    name: String,
    events_ms: f64,
    draw_ms: f64,
    submit_ms: f64,
}

/// Per-system detail, only populated when `IGNIT_PERF_DETAIL` is enabled.
#[derive(Debug, Default)]
struct SystemProfiler {
    timings: Mutex<HashMap<String, SystemTiming>>,
}

#[derive(Debug, Clone, Copy, Default)]
struct SystemTiming {
    last_ms: f64,
    total_ms: f64,
    runs: u64,
}

impl SystemProfiler {
    fn record(&self, name: &str, duration: std::time::Duration) {
        let mut timings = self
            .timings
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = timings.entry(name.to_string()).or_default();
        let ms = duration.as_secs_f64() * 1000.0;
        entry.last_ms = ms;
        entry.total_ms += ms;
        entry.runs += 1;
    }

    fn take_window(&self) -> Vec<(String, f64, f64)> {
        let mut timings = self
            .timings
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut rows = timings
            .drain()
            .map(|(name, timing)| {
                let average = timing.total_ms / timing.runs.max(1) as f64;
                (name, average, timing.last_ms)
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        rows
    }
}

struct TimedSystem {
    inner: Box<dyn ignit_ecs::System>,
    name: String,
    profiler: Arc<SystemProfiler>,
}

impl TimedSystem {
    fn new(inner: Box<dyn ignit_ecs::System>, profiler: Arc<SystemProfiler>) -> Self {
        let name = inner.name().to_string();
        Self {
            inner,
            name,
            profiler,
        }
    }
}

impl ignit_ecs::System for TimedSystem {
    fn name(&self) -> &str {
        &self.name
    }

    fn access(&self) -> &ignit_ecs::ComponentAccess {
        self.inner.access()
    }

    fn run(&mut self, world: &ignit_ecs::World, commands: &mut ignit_ecs::Commands) {
        let start = std::time::Instant::now();
        self.inner.run(world, commands);
        self.profiler.record(&self.name, start.elapsed());
    }

    fn desired_interval(&self) -> Option<std::time::Duration> {
        self.inner.desired_interval()
    }
}

fn performance_detail_enabled() -> bool {
    std::env::var("IGNIT_PERF_DETAIL")
        .ok()
        .is_some_and(|value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "" | "0" | "false" | "no" | "off"
            )
        })
}

/// Cumulative creation counters sampled once per timing-log window.
#[derive(Debug, Clone, Copy, Default)]
struct PerfCounterSnapshot {
    shader_modules: u64,
    unique_wgsl: u64,
    pipelines: u64,
    material_hits: u64,
    material_misses: u64,
    sky_updates: u64,
}

/// A wheel event held back from game input until the UI has processed it.
///
/// Winit reports wheel deltas as Copy values, so this keeps the event alive
/// without borrowing the original `WindowEvent`.
struct DeferredWheel {
    device_id: DeviceId,
    delta: MouseScrollDelta,
    phase: TouchPhase,
}

/// Display refresh rate in millihertz.
///
/// winit's monitor API is authoritative where it works. Android reports no
/// value there, so fall back to the platform query captured during startup.
fn query_refresh_rate_mhz(window: &winit::window::Window) -> Option<u32> {
    if let Some(mhz) = window
        .current_monitor()
        .and_then(|monitor| monitor.refresh_rate_millihertz())
        .filter(|mhz| *mhz > 0)
    {
        return Some(mhz);
    }

    crate::android_performance::display_refresh_rate_millihertz()
}

/// Approximate DPI from a window scale factor.
///
/// Android scale factors are density buckets relative to 160 DPI; desktop
/// scale factors are relative to 96 DPI.
fn effective_dpi(scale_factor: f64) -> u32 {
    #[cfg(target_os = "android")]
    const BASE_DPI: f64 = 160.0;
    #[cfg(not(target_os = "android"))]
    const BASE_DPI: f64 = 96.0;

    (scale_factor * BASE_DPI).round().max(1.0) as u32
}

/// Offscreen colour target the scene renders into while the viewport floats.
struct SceneTargetTexture {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
}

/// Consecutive `Suboptimal` acquisitions before the swapchain is recreated.
///
/// A single suboptimal acquire is normal while a resize or fullscreen
/// transition settles; recreating the swapchain for every one of those would
/// stall presentation for no benefit. A persistent streak is the case wgpu
/// recommends reconfiguring for.
const SUBOPTIMAL_RECOVERY_STREAK: u32 = 5;

/// Healthy acquisitions required before another automatic recovery attempt.
///
/// This bounds swapchain churn on drivers that keep reporting `Suboptimal`: a
/// recovery that did not help is not retried every few frames.
const SURFACE_RECOVERY_REARM_FRAMES: u32 = 120;

/// Why the runtime wants to recreate the swapchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceReconfigure {
    /// The driver handed out a usable but suboptimal texture.
    Suboptimal,
    /// The swapchain no longer matches the surface and cannot be presented.
    Outdated,
}

/// Tracks surface acquisition problems that need a swapchain recreation.
///
/// wgpu hands out a usable texture for `Suboptimal`, but the swapchain no
/// longer matches the surface; on some Wayland compositors and drivers the
/// condition persists until the swapchain is recreated. `Outdated` cannot be
/// presented at all. Both are recovered by reconfiguring the surface, which
/// must happen between frames because `Surface::configure` panics while a
/// `SurfaceTexture` is alive.
#[derive(Debug, Default)]
struct SurfaceRecovery {
    /// Consecutive `Suboptimal` acquisitions since the last healthy one.
    suboptimal_streak: u32,
    /// Consecutive healthy acquisitions, used to re-arm recovery.
    healthy_streak: u32,
    /// Whether a recovery `configure` was already attempted for the current
    /// suboptimal episode.
    recovery_attempted: bool,
    /// Whether the current `Outdated` episode was already logged.
    outdated_logged: bool,
    /// Whether an acquisition problem is currently being handled.
    episode_active: bool,
    /// The pending swapchain recreation, if any.
    pending: Option<SurfaceReconfigure>,
}

impl SurfaceRecovery {
    /// Records a `Suboptimal` acquisition.
    ///
    /// The runtime keeps rendering with the texture it received; once the
    /// streak is long enough (and recovery was not attempted yet) the next
    /// frame recreates the swapchain.
    ///
    /// Returns `true` on the first frame of an episode so the caller can log
    /// the acquisition once.
    fn on_suboptimal(&mut self) -> bool {
        let first = self.suboptimal_streak == 0;
        self.healthy_streak = 0;
        self.outdated_logged = false;
        self.episode_active = true;
        self.suboptimal_streak = self.suboptimal_streak.saturating_add(1);
        if self.suboptimal_streak >= SUBOPTIMAL_RECOVERY_STREAK
            && !self.recovery_attempted
            && self.pending.is_none()
        {
            self.recovery_attempted = true;
            self.pending = Some(SurfaceReconfigure::Suboptimal);
        }
        first
    }

    /// Records an `Outdated` acquisition, which cannot be presented.
    ///
    /// Returns `true` the first time in an episode so the caller warns once.
    fn on_outdated(&mut self) -> bool {
        self.healthy_streak = 0;
        self.suboptimal_streak = 0;
        self.recovery_attempted = true;
        self.episode_active = true;
        // `Outdated` is always recovered on the next frame, even if a
        // suboptimal recovery is already pending.
        self.pending = Some(SurfaceReconfigure::Outdated);
        let first = !self.outdated_logged;
        self.outdated_logged = true;
        first
    }

    /// Records a healthy acquisition.
    ///
    /// Returns `true` when this ends an acquisition-problem episode.
    fn on_success(&mut self) -> bool {
        let ended = std::mem::take(&mut self.episode_active);
        self.suboptimal_streak = 0;
        self.outdated_logged = false;
        self.healthy_streak = self.healthy_streak.saturating_add(1);
        if self.healthy_streak >= SURFACE_RECOVERY_REARM_FRAMES {
            self.recovery_attempted = false;
        }
        ended
    }

    /// Takes the pending swapchain recreation, if the surface may be
    /// reconfigured now.
    fn take_pending(&mut self) -> Option<SurfaceReconfigure> {
        self.pending.take()
    }

    /// Puts a recreation back because it could not be performed yet.
    fn restore_pending(&mut self, reason: SurfaceReconfigure) {
        self.pending = Some(reason);
    }
}

/// Event-loop driver for a single [`Module`].
///
/// Owns the winit application state, ECS [`World`](ignit_ecs::World), core,
/// UI, and game schedules, input state, renderer, performance capture, and
/// overlay renderers. Created implicitly by [`ModuleRuntime::liftoff`]; most
/// applications use [`App::liftoff`](crate::App::liftoff) instead of
/// constructing it directly.
pub struct ModuleRuntime {
    module: Box<dyn Module>,
    settings: AppSettings,
    state: AppState,
    input_state: InputState,
    timer: Option<Timer>,
    frame_limiter: FrameLimiter,
    ecs_world: ignit_ecs::World,
    core_schedule: Schedule,
    game_schedule: Schedule,
    ui_schedule: crate::ui_schedule::UiSchedule,
    module_setup_done: bool,
    renderer: Option<ignit_renderer::Renderer>,
    frame_timings: FrameStageScratch,
    update_timings: UpdateTimings,
    perf_counters: PerfCounterSnapshot,
    performance_csv: Option<PerformanceCsvRecorder>,
    performance_metadata: Option<serde_json::Value>,
    surface_status: SurfaceStatusCounters,
    /// Swapchain recreation requests raised by surface acquisition.
    surface_recovery: SurfaceRecovery,
    gpu_complete_pending: VecDeque<Arc<OnceLock<f64>>>,
    gpu_complete_ms: f64,
    perf_detail: bool,
    system_profiler: Option<Arc<SystemProfiler>>,
    overlay_detail: Vec<OverlayTiming>,
    /// Render-scale and render-resolution changes since the last CSV row.
    capture_changes: CaptureChanges,
    /// Last render scale applied to the renderer, used to detect manual or
    /// adaptive changes between rows.
    last_applied_render_scale: Option<f32>,
    /// Camera aspect overridden by an inset scene viewport, restored when the
    /// viewport returns to the full surface.
    scene_viewport_saved_aspect: Option<(ignit_ecs::Entity, f32)>,
    /// Offscreen scene colour target used while the viewport floats.
    scene_target: Option<SceneTargetTexture>,
    /// Revision exposed to the UI when the scene target changes.
    scene_target_revision: u64,
    /// GPU timestamp generation seen at the previous CSV row, used to mark
    /// stalled timestamp readbacks.
    last_window_gpu_timestamp_generation: Option<u64>,
    /// Adaptive render-scale state, updated once per FPS window.
    adaptive_render_scale: AdaptiveRenderScale,
    /// Native window size in physical pixels.
    window_size: cgmath::Vector2<u32>,
    /// Configured swapchain surface size.
    surface_size: cgmath::Vector2<u32>,
    /// Present mode actually selected for the surface.
    present_mode: wgpu::PresentMode,
    /// VSync preference currently applied to the surface.
    last_vsync: bool,
    /// Configured swapchain frame latency.
    frame_latency: u32,
    /// Window scale factor (Android density / 160).
    scale_factor: f64,
    /// Display refresh rate in millihertz, when the platform reports one.
    refresh_rate_mhz: Option<u32>,
    back_press_count: u8,
    last_back_press: Option<std::time::Instant>,
    /// Touch events deferred for game-input processing.
    ///
    /// During `window_event`, touches are queued for the UI update phase but
    /// game-input processing is deferred to `update()`. This lets the UI
    /// declare pointer capture before the game decides whether to forward them.
    deferred_touches: Vec<winit::event::Touch>,
    /// Wheel events deferred for game-input processing.
    ///
    /// Like touches, a wheel is queued for the UI immediately but its
    /// game-input handling waits for `update()`, so the UI can claim it first.
    deferred_wheels: Vec<DeferredWheel>,
    /// Whether the mouse pointer is currently over the window surface.
    ///
    /// Used to defer `set_cursor_grab` calls: on Wayland, requesting a grab
    /// with no pointer over the surface leaves winit's grab bookkeeping out
    /// of sync and can make it issue a second `confine_pointer` without
    /// releasing the previous one — a fatal `already_constrained` protocol
    /// error. The grab is applied on the next `CursorEntered` instead.
    pointer_over_window: bool,
    /// Whether the window currently has keyboard focus.
    window_focused: bool,
    /// Desired grab state for apps that set [`CursorGrabConfig`] without a
    /// [`CursorGrabState`] resource. When the resource exists it takes
    /// precedence, so direct writes to it are still honoured.
    cursor_grab_desired: bool,
    /// Cursor icon last applied to the window, so the UI only talks to the
    /// windowing backend when the hovered affordance changes.
    last_cursor_icon: CursorIcon,
    /// Overlay renderers, owned by the runtime (not the ECS world) so that
    /// `update()` can call `process_events()` with `&mut World` without
    /// borrow-checker conflicts.
    overlay_renderers: std::sync::Mutex<Vec<Box<dyn crate::render_overlay::LayerRenderer>>>,
    #[cfg(all(
        feature = "gamepad_gilrs",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    /// Gamepad event source. `None` when gilrs fails to initialize (e.g. no
    /// input subsystem) — the app runs without gamepad support instead of
    /// panicking at startup.
    gil: Option<Gilrs>,
    #[cfg(all(feature = "gamepad_input_poll", target_os = "ios"))]
    ios_gamepad: crate::ios_gamepad::IosGamepad,
}

impl ModuleRuntime {
    /// Runs the application event loop until the module requests an exit.
    ///
    /// Initializes logging, inserts the built-in ECS resources, creates the
    /// window/GPU context and renderer on first resume, calls
    /// [`Module::setup`] once, registers overlays and UI
    /// systems, and then drives updates and redraws. Performance detail
    /// profiling can be enabled with `IGNIT_PERF_DETAIL=1`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use ignit_app::{AppSettings, Module, ModuleRuntime};
    /// use ignit_ecs::{System, World};
    /// use wgpu::{Device, Queue};
    ///
    /// struct Game;
    ///
    /// impl Module for Game {
    ///     fn setup(
    ///         &self,
    ///         _world: &mut World,
    ///         _device: &Device,
    ///         _queue: &Queue,
    ///     ) -> Vec<Box<dyn System>> {
    ///         Vec::new()
    ///     }
    /// }
    ///
    /// # fn main() -> Result<(), winit::error::EventLoopError> {
    /// let event_loop = winit::event_loop::EventLoop::builder().build()?;
    /// ModuleRuntime::liftoff(event_loop, AppSettings::default(), Game)
    /// # }
    /// ```
    pub fn liftoff<M: Module + 'static>(
        event_loop: EventLoop<()>,
        settings: AppSettings,
        module: M,
    ) -> Result<(), EventLoopError> {
        logging::init();

        info!("Ignit Runtime (Module)");
        info!(" --- @SakulFlee --- ");

        let perf_detail = performance_detail_enabled();
        if perf_detail {
            info!("PERF detail: per-system and per-overlay timings enabled");
        }
        let system_profiler = perf_detail.then(|| Arc::new(SystemProfiler::default()));
        let last_vsync = settings.vsync_enabled;

        let mut runtime = Self {
            module: Box::new(module),
            settings,
            state: AppState::Starting,
            input_state: InputState::new(),
            timer: None,
            frame_limiter: FrameLimiter::default(),
            ecs_world: ignit_ecs::World::new(),
            core_schedule: make_core_schedule(),
            game_schedule: Schedule::new(),
            ui_schedule: crate::ui_schedule::UiSchedule::new(),
            module_setup_done: false,
            renderer: None,
            frame_timings: FrameStageScratch::new(),
            update_timings: UpdateTimings::default(),
            perf_counters: PerfCounterSnapshot::default(),
            performance_csv: None,
            performance_metadata: None,
            surface_status: SurfaceStatusCounters::default(),
            surface_recovery: SurfaceRecovery::default(),
            gpu_complete_pending: VecDeque::new(),
            gpu_complete_ms: 0.0,
            perf_detail,
            system_profiler,
            overlay_detail: Vec::new(),
            capture_changes: CaptureChanges::default(),
            last_applied_render_scale: None,
            scene_viewport_saved_aspect: None,
            scene_target: None,
            scene_target_revision: 0,
            // Start at generation zero so a capture that never receives a
            // sample marks its first window as stale instead of assuming the
            // zeroed GPU columns are real measurements.
            last_window_gpu_timestamp_generation: Some(0),
            adaptive_render_scale: AdaptiveRenderScale::default(),
            window_size: cgmath::Vector2::new(0, 0),
            surface_size: cgmath::Vector2::new(0, 0),
            present_mode: wgpu::PresentMode::AutoVsync,
            last_vsync,
            frame_latency: 2,
            scale_factor: 1.0,
            refresh_rate_mhz: None,
            back_press_count: 0,
            last_back_press: None,
            deferred_touches: Vec::new(),
            deferred_wheels: Vec::new(),
            pointer_over_window: false,
            window_focused: false,
            cursor_grab_desired: false,
            last_cursor_icon: CursorIcon::Default,
            overlay_renderers: std::sync::Mutex::new(Vec::new()),
            #[cfg(all(
                feature = "gamepad_gilrs",
                not(any(target_os = "android", target_os = "ios"))
            ))]
            gil: match Gilrs::new() {
                Ok(gil) => Some(gil),
                Err(e) => {
                    warn!("Gamepad input unavailable, continuing without: {e}");
                    None
                }
            },
            #[cfg(all(feature = "gamepad_input_poll", target_os = "ios"))]
            ios_gamepad: crate::ios_gamepad::IosGamepad::new(),
        };

        // Initialise built-in ECS resources
        runtime.ecs_world.insert_resource(FrameCounter(0));
        runtime.ecs_world.insert_resource(DeltaTime(0.0));
        runtime
            .ecs_world
            .insert_resource(crate::CameraControlSettings::default());
        runtime.ecs_world.insert_resource(ShadowSettings::default());
        runtime.ecs_world.insert_resource(FpsStats::default());
        runtime.ecs_world.insert_resource(FrameTimings::default());
        runtime
            .ecs_world
            .insert_resource(PerformanceLogConfig::for_current_build());
        runtime.ecs_world.insert_resource(TotalTime(0.0));
        runtime
            .ecs_world
            .insert_resource(InputSnapshot(InputState::new()));
        runtime
            .ecs_world
            .insert_resource(CursorPosition(cgmath::Vector2::new(0.0, 0.0)));
        runtime
            .ecs_world
            .insert_resource(WindowSize(cgmath::Vector2::new(0, 0)));
        runtime.ecs_world.insert_resource(EngineEvents::default());
        runtime
            .ecs_world
            .insert_resource(ignit_ecs::Events::<CameraCommand>::new());
        runtime.ecs_world.insert_resource(CameraStore::new());

        event_loop.run_app(&mut runtime)
    }

    /// Current VSync preference, including runtime changes from the debug UI.
    fn vsync_enabled(&self) -> bool {
        self.ecs_world
            .get_resource::<crate::RenderSettings>()
            .map(|settings| settings.vsync_enabled)
            .unwrap_or(self.settings.vsync_enabled)
    }

    /// Recomputes the internal render resolution from the current settings and
    /// applies it to the renderer.
    fn sync_render_resolution(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let settings = self
            .ecs_world
            .get_resource::<crate::RenderSettings>()
            .map(|settings| *settings)
            .unwrap_or_default();

        let scale_changed = self
            .last_applied_render_scale
            .is_some_and(|previous| (previous - settings.render_scale).abs() > 0.0001);
        if scale_changed {
            self.capture_changes.render_scale_changes =
                self.capture_changes.render_scale_changes.saturating_add(1);
        }
        self.last_applied_render_scale = Some(settings.render_scale);

        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if self.surface_size.x == 0 || self.surface_size.y == 0 {
            return;
        }

        let desired = scaled_resolution(self.surface_size, settings.render_scale);

        renderer.set_surface_resolution(self.surface_size);
        if renderer.render_resolution() != desired {
            self.capture_changes.render_resolution_changes = self
                .capture_changes
                .render_resolution_changes
                .saturating_add(1);
            info!(
                "Render resolution changed: {}x{} -> {}x{} (surface {}x{}, scale {:.2})",
                renderer.render_resolution().x,
                renderer.render_resolution().y,
                desired.x,
                desired.y,
                self.surface_size.x,
                self.surface_size.y,
                settings.render_scale,
            );
            renderer.change_resolution(desired, device, queue);
        }
    }

    /// Refreshes the cached window, surface, and display properties.
    fn update_display_info(
        &mut self,
        window: &winit::window::Window,
        config: &wgpu::SurfaceConfiguration,
    ) {
        let inner = window.inner_size();
        self.window_size = cgmath::Vector2::new(inner.width, inner.height);
        self.surface_size = cgmath::Vector2::new(config.width, config.height);
        self.present_mode = config.present_mode;
        self.frame_latency = config.desired_maximum_frame_latency;
        self.scale_factor = window.scale_factor();
        self.refresh_rate_mhz = query_refresh_rate_mhz(window);
    }

    /// Applies a surface size to input, ECS state, scene targets, and the
    /// active camera.
    ///
    /// Shared by `WindowEvent::Resized` and swapchain recovery so both paths
    /// leave the runtime consistent with the surface.
    fn apply_surface_size(&mut self, ctx: &AppContext, size: winit::dpi::PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }

        self.input_state.surface_resize(size);
        self.ecs_world
            .insert_resource(WindowSize(cgmath::Vector2::new(size.width, size.height)));

        // Recreate scene targets at the render scale for the new surface size.
        // 2D and UI keep the full surface resolution.
        self.sync_render_resolution(ctx.device(), ctx.queue());

        // Update camera aspect ratio so the projection isn't stretched.
        let aspect = size.width as f32 / size.height as f32;
        if let Some(active_camera) = self.ecs_world.get_resource::<ActiveCamera>() {
            let eid = active_camera.0.index;
            if let Some(desc_store) = self.ecs_world.get_component_store_mut::<CameraDescriptor>()
                && let Some(idx) = desc_store.sparse.get(eid).copied().flatten()
            {
                desc_store.get_mut_store().components[idx].aspect = aspect;
            }
            if let Some(dirty_store) = self.ecs_world.get_component_store_mut::<CameraDirty>()
                && let Some(idx) = dirty_store.sparse.get(eid).copied().flatten()
            {
                dirty_store.get_mut_store().components[idx].0 = true;
            }
        }
    }

    /// Samples the per-row display and resolution fields for a capture.
    fn capture_snapshot(&mut self) -> CaptureSnapshot {
        let settings = self
            .ecs_world
            .get_resource::<crate::RenderSettings>()
            .map(|settings| *settings)
            .unwrap_or_default();
        let (render_size, gpu_timestamps_supported, gpu_timestamp_generation) = self
            .renderer
            .as_ref()
            .map(|renderer| {
                (
                    renderer.render_resolution(),
                    renderer.gpu_timestamps_supported(),
                    renderer.gpu_timestamp_generation(),
                )
            })
            .unwrap_or((self.surface_size, false, 0));

        let gpu_timestamps_stale = gpu_timestamps_supported
            && self
                .last_window_gpu_timestamp_generation
                .is_some_and(|generation| generation == gpu_timestamp_generation);
        self.last_window_gpu_timestamp_generation =
            gpu_timestamps_supported.then_some(gpu_timestamp_generation);

        let volumetric = self
            .ecs_world
            .get_resource::<VolumetricSettings>()
            .map(|settings| *settings)
            .unwrap_or_default();
        let (volumetric_grid, volumetric_integration_steps) = if volumetric.enabled {
            (
                volumetric.quality.resolved_grid(
                    render_size.x,
                    render_size.y,
                    volumetric.max_distance,
                ),
                volumetric.quality.integration_steps(
                    render_size.x,
                    render_size.y,
                    volumetric.max_distance,
                ),
            )
        } else {
            ([0; 3], 0)
        };

        CaptureSnapshot {
            window_width: self.window_size.x,
            window_height: self.window_size.y,
            surface_width: self.surface_size.x,
            surface_height: self.surface_size.y,
            render_width: render_size.x,
            render_height: render_size.y,
            render_scale: settings.render_scale,
            scale_factor: self.scale_factor,
            dpi: effective_dpi(self.scale_factor),
            refresh_rate_mhz: self.refresh_rate_mhz,
            present_mode: present_mode_name(self.present_mode),
            frame_latency: self.frame_latency,
            fps_limit: settings.fps_limit,
            gpu_timestamps_supported,
            gpu_timestamps_stale,
            volumetric_grid,
            volumetric_integration_steps,
        }
    }

    /// Adjusts the render scale once per completed FPS window.
    fn adapt_render_scale(&mut self, fps: u32) {
        let Some(settings) = self
            .ecs_world
            .get_resource::<crate::RenderSettings>()
            .map(|settings| *settings)
        else {
            return;
        };
        if !settings.adaptive_render_scale {
            return;
        }

        let target = effective_target_fps(
            settings.target_fps,
            self.refresh_rate_mhz,
            settings.fps_limit.filter(|_| !settings.vsync_enabled),
        );
        let Some(next) = self.adaptive_render_scale.update(
            settings.render_scale,
            fps,
            target,
            settings.min_render_scale,
            settings.max_render_scale,
        ) else {
            return;
        };

        let mut updated = settings;
        updated.render_scale = next;
        self.ecs_world.insert_resource(updated);
        info!(
            "Adaptive render scale {:.2} -> {:.2} (fps={fps}, target={target}, refresh_mhz={:?})",
            settings.render_scale, next, self.refresh_rate_mhz,
        );
    }

    /// Applies the UI's dock viewport to the renderer and the active camera.
    ///
    /// A full-window viewport keeps the existing fast path and leaves the
    /// authored camera aspect untouched. An inset viewport shrinks the scene
    /// rect, matches the camera aspect to it, and clears the remaining surface
    /// to the theme background.
    fn apply_scene_viewport(&mut self) {
        let surface_width = self.surface_size.x as f32;
        let surface_height = self.surface_size.y as f32;
        let viewport = self
            .ecs_world
            .get_resource::<SceneViewport>()
            .map(|viewport| *viewport)
            .unwrap_or_default();
        let inset = viewport.valid
            && viewport.visible
            && !viewport.is_full(surface_width, surface_height)
            && viewport.width > 0.0
            && viewport.height > 0.0;

        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_scene_visible(viewport.visible);
            renderer.set_scene_viewport(inset.then(|| {
                ignit_renderer::SceneViewportRect::new(
                    viewport.x.round().max(0.0) as u32,
                    viewport.y.round().max(0.0) as u32,
                    viewport.width.round().max(1.0) as u32,
                    viewport.height.round().max(1.0) as u32,
                )
            }));
            renderer.set_viewport_background(viewport.background);
        }

        if inset {
            let Some(aspect) = viewport.aspect() else {
                return;
            };
            let Some(active) = self.ecs_world.get_resource::<ActiveCamera>().map(|a| a.0) else {
                return;
            };
            if self
                .scene_viewport_saved_aspect
                .is_none_or(|(saved, _)| saved != active)
            {
                let store = self.ecs_world.get_component_store::<CameraDescriptor>();
                let current = store
                    .as_ref()
                    .and_then(|store| store.get_component(active.index))
                    .map(|descriptor| descriptor.aspect);
                if let Some(current) = current {
                    self.scene_viewport_saved_aspect = Some((active, current));
                }
            }
            if let Some(store) = self.ecs_world.get_component_store_mut::<CameraDescriptor>()
                && let Some(descriptor) = store.get_mut_store().get_component_mut(active.index)
                && (descriptor.aspect - aspect).abs() > 1.0e-4
            {
                descriptor.aspect = aspect;
            }
        } else if let Some((entity, aspect)) = self.scene_viewport_saved_aspect.take()
            && let Some(store) = self.ecs_world.get_component_store_mut::<CameraDescriptor>()
            && let Some(descriptor) = store.get_mut_store().get_component_mut(entity.index)
        {
            descriptor.aspect = aspect;
        }
    }

    /// Publishes the render-stage atlas view for the UI layer.
    ///
    /// The renderer owns the texture; the revision only changes when the
    /// renderer is recreated, so the UI re-registers its bind group at most
    /// once per format change.
    fn sync_debug_atlas(&mut self) {
        let (view, revision) = match self.renderer.as_ref() {
            Some(renderer) => (
                Some(renderer.debug_atlas_view().clone()),
                renderer.debug_atlas_revision(),
            ),
            None => (None, 0),
        };
        self.ecs_world
            .insert_resource(ignit_ecs_bridge::DebugViewAtlas { view, revision });
    }

    /// Creates or reuses the offscreen scene target for the floating viewport.
    ///
    /// Returns the view the scene should render into, and publishes the target
    /// for the UI layer. Returns `None` while the scene renders directly into
    /// the surface.
    fn sync_scene_target(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        let texture_mode = self
            .ecs_world
            .get_resource::<ScenePresentationMode>()
            .is_some_and(|mode| mode.is_texture());
        let viewport = self
            .ecs_world
            .get_resource::<SceneViewport>()
            .map(|viewport| *viewport)
            .unwrap_or_default();
        let size = self.surface_size;
        if !texture_mode || !viewport.visible || size.x == 0 || size.y == 0 {
            if self.scene_target.take().is_some() {
                self.scene_target_revision = self.scene_target_revision.wrapping_add(1);
            }
            self.ecs_world.insert_resource(SceneTargetSurface {
                view: None,
                width: 0,
                height: 0,
                source: [0.0; 4],
                revision: self.scene_target_revision,
            });
            return None;
        }
        let format = self
            .ecs_world
            .get_resource::<SurfaceFormatResource>()
            .map(|format| format.0)
            .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);
        let recreate = self.scene_target.as_ref().is_none_or(|target| {
            target.width != size.x || target.height != size.y || target.format != format
        });
        if recreate {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Ignit::SceneTarget"),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.scene_target = Some(SceneTargetTexture {
                _texture: texture,
                view,
                width: size.x,
                height: size.y,
                format,
            });
            self.scene_target_revision = self.scene_target_revision.wrapping_add(1);
        }
        let target = self.scene_target.as_ref()?;
        let view = target.view.clone();
        self.ecs_world.insert_resource(SceneTargetSurface {
            view: Some(view.clone()),
            width: target.width,
            height: target.height,
            source: [viewport.x, viewport.y, viewport.width, viewport.height],
            revision: self.scene_target_revision,
        });
        Some(view)
    }

    fn redraw(&mut self) {
        self.poll_gpu_complete();
        let t_start = std::time::Instant::now();

        let ctx = match &self.state {
            AppState::Ready(ctx) => ctx.clone(),
            _ => {
                error!(
                    "Trying to redraw when app state is in a non-ready state! ({:?})",
                    self.state
                );
                return;
            }
        };

        let lock = ctx_lock!(ctx);
        let d_surface_lock = t_start.elapsed();

        // Recreate the swapchain when the previous acquisition reported a
        // suboptimal or outdated surface. This must happen between frames
        // because `Surface::configure` panics while a `SurfaceTexture` is
        // alive; the recovery request is only raised after a frame has been
        // presented. A runtime VSync toggle uses the same path so both changes
        // share one configuration.
        let vsync = self.vsync_enabled();
        let surface_recovery = self.surface_recovery.take_pending();
        let vsync_changed = vsync != self.last_vsync;
        if surface_recovery.is_some() || vsync_changed {
            let window_size = lock.window().inner_size();
            if window_size.width == 0 || window_size.height == 0 {
                // A zero-sized surface cannot be configured; retry once the
                // window has a size again.
                if let Some(reason) = surface_recovery {
                    self.surface_recovery.restore_pending(reason);
                }
            } else {
                let configuration =
                    lock.make_surface_configuration(vsync, self.settings.present_mode);
                lock.reconfigure_surface(&configuration);
                self.update_display_info(lock.window(), &configuration);
                self.apply_surface_size(&lock, window_size);
                self.last_vsync = vsync;
                match surface_recovery {
                    Some(SurfaceReconfigure::Suboptimal) => warn!(
                        "Recreated the swapchain after a suboptimal surface texture ({}x{}, {:?})",
                        configuration.width, configuration.height, configuration.present_mode
                    ),
                    Some(SurfaceReconfigure::Outdated) => debug!(
                        "Recreated the swapchain after the surface texture became outdated \
                         ({}x{}, {:?})",
                        configuration.width, configuration.height, configuration.present_mode
                    ),
                    None => {}
                }
                if vsync_changed {
                    info!(
                        "Runtime VSync {} (present mode {:?})",
                        if vsync { "enabled" } else { "disabled" },
                        configuration.present_mode,
                    );
                }
            }
        }

        let t_surface_acquire_start = std::time::Instant::now();
        let frame = match lock.current_surface_texture() {
            CurrentSurfaceTexture::Success(surface_texture) => {
                self.surface_status.success += 1;
                if self.surface_recovery.on_success() {
                    debug!("Surface texture acquisition recovered");
                }
                surface_texture
            }
            CurrentSurfaceTexture::Suboptimal(surface_texture) => {
                self.surface_status.suboptimal += 1;
                if self.surface_recovery.on_suboptimal() {
                    debug!("Suboptimal surface texture acquired");
                }
                surface_texture
            }
            CurrentSurfaceTexture::Timeout => {
                self.surface_status.timeout += 1;
                warn!("Acquiring next surface texture encountered a timeout!");
                return;
            }
            CurrentSurfaceTexture::Occluded => {
                self.surface_status.occluded += 1;
                warn!("Cannot acquire next surface texture as the surface is current occluded!");
                return;
            }
            CurrentSurfaceTexture::Outdated => {
                self.surface_status.outdated += 1;
                if self.surface_recovery.on_outdated() {
                    warn!("Surface texture is outdated; recreating the swapchain");
                }
                return;
            }
            CurrentSurfaceTexture::Lost => {
                self.surface_status.lost += 1;
                warn!("Surface was lost, cannot acquire next surface texture!");
                return;
            }
            CurrentSurfaceTexture::Validation => {
                self.surface_status.validation += 1;
                warn!("Encountered a validation error while acquiring surface texture");
                return;
            }
        };

        let d_surface_acquire = t_surface_acquire_start.elapsed();

        let format = lock.get_first_view_format();
        let device = lock.device();
        let queue = lock.queue();

        // Apply the current render scale before creating any scene targets.
        self.sync_render_resolution(device, queue);

        let t_surface_view_start = std::time::Instant::now();
        let view: wgpu::TextureView = frame.texture.create_view(&TextureViewDescriptor {
            format: Some(format),
            ..TextureViewDescriptor::default()
        });
        let d_surface_view = t_surface_view_start.elapsed();

        // Apply runtime renderer controls before recording the frame. This
        // lets the debug UI and app systems change AA without recreating the
        // renderer.
        if let (Some(renderer), Some(settings)) = (
            &mut self.renderer,
            self.ecs_world
                .get_resource::<crate::RenderSettings>()
                .map(|settings| *settings),
        ) {
            if renderer.anti_aliasing() != settings.anti_aliasing {
                info!(
                    "Renderer anti-aliasing changed to {:?}",
                    settings.anti_aliasing
                );
                renderer.set_anti_aliasing(settings.anti_aliasing);
            }
            if renderer.smaa_quality() != settings.smaa_quality {
                info!(
                    "Renderer SMAA quality changed to {:?}",
                    settings.smaa_quality
                );
                renderer.set_smaa_quality(settings.smaa_quality);
            }
            let exposure_changed = (renderer.exposure() - settings.exposure).abs() > 1.0e-5;
            let (bloom_enabled, bloom_threshold, bloom_intensity) = renderer.bloom();
            let bloom_changed = bloom_enabled != settings.bloom_enabled
                || (bloom_threshold - settings.bloom_threshold).abs() > 1.0e-5
                || (bloom_intensity - settings.bloom_intensity).abs() > 1.0e-5;
            let light_glare_changed = renderer.light_glare() != settings.light_glare;
            let contrast_changed = (renderer.contrast() - settings.contrast).abs() > 1.0e-5;
            let deferred_changed = renderer.deferred_enabled() != settings.deferred_enabled;
            let (reflections_enabled, reflection_intensity) = renderer.reflections();
            let reflections_changed = reflections_enabled != settings.reflections_enabled
                || (reflection_intensity - settings.reflection_intensity).abs() > 1.0e-5;
            let (
                glare_stars,
                glare_star_arms,
                glare_star_inner,
                glare_star_outer,
                glare_star_length,
            ) = renderer.glare_stars();
            let glare_star_changed = glare_stars != settings.glare_stars
                || glare_star_arms != settings.glare_star_arms
                || (glare_star_inner - settings.glare_star_inner).abs() > 1.0e-5
                || (glare_star_outer - settings.glare_star_outer).abs() > 1.0e-5
                || (glare_star_length - settings.glare_star_length).abs() > 1.0e-5;
            renderer.set_exposure(settings.exposure);
            renderer.set_bloom(
                settings.bloom_enabled,
                settings.bloom_threshold,
                settings.bloom_intensity,
            );
            renderer.set_light_glare(settings.light_glare);
            renderer.set_contrast(settings.contrast);
            renderer.set_deferred_enabled(settings.deferred_enabled);
            renderer.set_reflections(settings.reflections_enabled, settings.reflection_intensity);
            renderer.set_dither(settings.dither);
            if renderer.debug_view() != settings.debug_view {
                renderer.set_debug_view(settings.debug_view);
            }
            if renderer.debug_shadow_layer() != settings.debug_shadow_layer {
                renderer.set_debug_shadow_layer(settings.debug_shadow_layer);
            }
            if renderer.debug_point_face() != settings.debug_point_face {
                renderer.set_debug_point_face(settings.debug_point_face);
            }
            renderer.set_debug_overview(settings.debug_overview);
            renderer.set_debug_channels(settings.debug_channels);
            renderer.set_debug_exposure(settings.debug_exposure);
            renderer.set_debug_bloom_mip(settings.debug_bloom_mip);
            renderer.set_debug_volume_slice(settings.debug_volume_slice);
            renderer.set_glare_stars(
                settings.glare_stars,
                settings.glare_star_arms,
                settings.glare_star_inner,
                settings.glare_star_outer,
                settings.glare_star_length,
            );
            if exposure_changed
                || bloom_changed
                || light_glare_changed
                || contrast_changed
                || deferred_changed
                || reflections_changed
                || glare_star_changed
            {
                info!(
                    "Renderer exposure/glare changed: exposure={}, bloom={}, threshold={}, intensity={}, light_glare={}, contrast={}, deferred={}, reflections={}, reflection_intensity={}, stars={}, arms={}, star_inner={}, star_outer={}, star_length={}",
                    settings.exposure,
                    settings.bloom_enabled,
                    settings.bloom_threshold,
                    settings.bloom_intensity,
                    settings.light_glare,
                    settings.contrast,
                    settings.deferred_enabled,
                    settings.reflections_enabled,
                    settings.reflection_intensity,
                    settings.glare_stars,
                    settings.glare_star_arms,
                    settings.glare_star_inner,
                    settings.glare_star_outer,
                    settings.glare_star_length,
                );
            }
        }

        let _t_ecs_start = std::time::Instant::now();

        // ─── section timing ──────────────────────────────────────────
        use std::time::Instant;
        let t_realize_start = Instant::now();

        // Apply camera commands before realization so changes take effect in
        // this frame without recreating entities or GPU cameras.
        apply_camera_commands(&mut self.ecs_world);

        // Dock/viewport state comes from the UI phase. Apply it before camera
        // realization so the active camera uses the reserved scene aspect.
        self.apply_scene_viewport();

        // Resolve parent/child and attachment transforms after gameplay,
        // physics, and editor updates, and before realization consumes them.
        ignit_ecs_bridge::propagate_transforms(&mut self.ecs_world);

        // Check for any model modifications BEFORE realize clears ModelDirty.
        // This catches newly-imported models (e.g. DamagedHelmet) whose
        // ModelDirty(true) is cleared by realize_models on the same frame;
        // if we checked AFTER realize, global_model_dirty would always be
        // false and shadow maps would never include the new model.
        let global_model_dirty = {
            if let Some(store) = self
                .ecs_world
                .get_component_store::<ignit_ecs_bridge::ModelDirty>()
            {
                store.dense.iter().any(|&eid| {
                    store
                        .sparse
                        .get(eid)
                        .copied()
                        .flatten()
                        .map(|idx| store.components[idx].0)
                        .unwrap_or(false)
                })
            } else {
                false
            }
        };

        // Realize all ECS state (needs &mut self.ecs_world)
        let t_realize_cameras_start = Instant::now();
        crate::systems::realize::realize_cameras(&mut self.ecs_world);
        let d_realize_cameras = t_realize_cameras_start.elapsed();
        let t_realize_lights_start = Instant::now();
        crate::systems::realize::realize_lights(&mut self.ecs_world);
        let d_realize_lights = t_realize_lights_start.elapsed();
        let t_env_start = Instant::now();
        crate::systems::realize::realize_environment(&mut self.ecs_world);
        let t_models_start = Instant::now();
        crate::systems::realize::realize_models(&mut self.ecs_world);
        let animation_delta = self
            .ecs_world
            .get_resource::<DeltaTime>()
            .map(|delta| delta.0 as f32)
            .unwrap_or(0.0);
        let animated_shadow_lights =
            crate::systems::animation::sys_animate(&self.ecs_world, animation_delta);

        // Animation updates skeleton joint worlds; resolve joint-anchored
        // slots and followers before this frame is extracted.
        if ignit_ecs_bridge::propagate_transforms(&mut self.ecs_world) {
            crate::systems::realize::realize_cameras(&mut self.ecs_world);
            crate::systems::realize::realize_lights(&mut self.ecs_world);
            crate::systems::realize::realize_models(&mut self.ecs_world);
        }
        let t_stagger_start = Instant::now();
        let d_realize = t_stagger_start - t_realize_start;
        let d_realize_env = t_models_start - t_env_start;
        let d_realize_models = t_stagger_start - t_models_start;

        // Check if new lights were added this frame (forces full bootstrap)
        let new_light_bootstrap = self
            .ecs_world
            .get_resource::<ignit_ecs_bridge::NewLightBootstrap>()
            .map(|n| n.0)
            .unwrap_or(false);
        if new_light_bootstrap {
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::NewLightBootstrap(false));
        }

        // Schedule shadow updates respecting the per-frame budget
        let dirty_set = crate::systems::stagger::sys_stagger_shadow_updates(
            &mut self.ecs_world,
            global_model_dirty,
            new_light_bootstrap,
            &animated_shadow_lights,
        );

        log::trace!(
            "stagger: gmd={} nlb={} dirty_set_len={}",
            global_model_dirty,
            new_light_bootstrap,
            dirty_set.len(),
        );
        let t_cull_start = Instant::now();
        let d_stagger = t_cull_start - t_stagger_start;

        // Optional freeze/unfreeze culling frustum shortcut.
        {
            use ignit_input::InputButton;
            use std::sync::atomic::Ordering;
            use winit::keyboard::PhysicalKey;

            static PREV_FREEZE: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);

            let freeze = self
                .ecs_world
                .get_resource::<crate::FreezeKeyConfig>()
                .and_then(|c| c.key.map(|key| (key, c.modifiers)));
            let modifiers = self
                .ecs_world
                .get_resource::<InputModifiers>()
                .map(|modifiers| modifiers.0)
                .unwrap_or_default();

            let input_res = self.ecs_world.get_resource::<InputSnapshot>();
            let pressed = freeze.is_some_and(|(freeze_key, freeze_modifiers)| {
                input_res
                    .map(|input| {
                        input
                            .0
                            .button_state_any(&InputButton::Keyboard(PhysicalKey::Code(freeze_key)))
                            .map(|(_, s)| s)
                            .unwrap_or(false)
                    })
                    .unwrap_or(false)
                    && modifiers.contains(freeze_modifiers)
            });

            if pressed && !PREV_FREEZE.load(Ordering::Relaxed) {
                // Rising edge — toggle frozen state.
                // Read the current state (immutable borrow of ecs_world).
                let was_frozen = self
                    .ecs_world
                    .get_resource::<ignit_ecs_bridge::FrozenFrustum>()
                    .and_then(|f| f.0.clone())
                    .is_some();

                // Read camera data while ecs_world is still immutably borrowed.
                let capture = if !was_frozen {
                    let active_cam = self
                        .ecs_world
                        .get_resource::<ignit_ecs_bridge::ActiveCamera>();
                    let store = self
                        .ecs_world
                        .get_resource::<ignit_ecs_bridge::CameraStore>();
                    active_cam.and_then(|active| {
                        store.and_then(|s| {
                            s.get(active.0.index).map(|arc_cam| {
                                let cam = arc_cam.read().unwrap();
                                ignit_ecs_bridge::FrozenFrustumData {
                                    frustum: cam.frustum(),
                                    perspective_view_projection_matrix: *cam
                                        .perspective_view_projection_matrix(),
                                }
                            })
                        })
                    })
                } else {
                    None
                };

                // Now mutate ecs_world.
                self.ecs_world
                    .insert_resource(ignit_ecs_bridge::FrozenFrustum(if was_frozen {
                        None
                    } else {
                        capture
                    }));
            }
            PREV_FREEZE.store(pressed, Ordering::Relaxed);
        }

        // CPU frustum culling — tests bounding spheres against the camera
        // frustum and compacts visible instances into a vertex buffer.
        crate::systems::cull::sys_frustum_cull(&mut self.ecs_world);

        // The debug overlay draws the shadow slots used by the previous
        // shadow pass. Copying them here avoids threading renderer internals
        // through `RenderOverlayContext`; a one-frame lag is fine for debug
        // visualisation.
        if let Some(shadow) = self
            .renderer
            .as_ref()
            .and_then(|renderer| renderer.shadow_renderer())
        {
            self.ecs_world
                .insert_resource(ShadowDebugData(*shadow.gpu_data()));
            self.ecs_world
                .insert_resource(ShadowLayerCount(shadow.layer_count()));
            self.ecs_world
                .insert_resource(ShadowCubeFaceCount(shadow.cube_face_views().len() as u32));
        }

        // Decide where the scene renders before borrowing the cull resource:
        // the floating viewport uses an offscreen target published to the UI.
        self.sync_debug_atlas();
        let scene_target = self.sync_scene_target(device);

        // Keep a borrow of the cull resource for the render call below.
        // This borrows self.ecs_world immutably — OK because all subsequent
        // accesses of ecs_world are also immutable.
        let cull_res = self
            .ecs_world
            .get_resource::<ignit_ecs_bridge::CullResource>();

        // Snapshot all renderer-facing ECS state. `RenderScene` owns cheap
        // `Arc`/wgpu clones, so the ECS is no longer borrowed during render.
        let t_bind_start = Instant::now();
        let scene = ignit_renderer::RenderScene::from_world(&self.ecs_world);
        let t_render_start = Instant::now();
        let d_cull_extract = t_bind_start - t_cull_start;
        let d_bind_group_models = t_render_start - t_bind_start;

        // The camera buffer is needed while recording main-encoder layers, so
        // clone the cheap handle before borrowing the renderer mutably.
        let camera_buffer = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.camera_buffer(&scene).clone());
        let scene_viewport = self
            .renderer
            .as_ref()
            .and_then(|renderer| renderer.scene_viewport());
        let screen_size = if let Some(size_res) = self.ecs_world.get_resource::<WindowSize>() {
            (size_res.0.x as f32, size_res.0.y as f32)
        } else {
            (800.0, 600.0)
        };

        let mut layer_renderers = self.overlay_renderers.lock().unwrap();
        layer_renderers.sort_by_key(|r| r.layer().index());

        let compute_workloads = self.ecs_world.get_resource::<crate::ComputeWorkloads>();
        let has_compute = compute_workloads.is_some_and(|workloads| !workloads.is_empty());

        let d_overlay_main = std::cell::Cell::new(std::time::Duration::ZERO);
        let d_overlay_submit = std::cell::Cell::new(std::time::Duration::ZERO);
        let main_target = scene_target.as_ref().unwrap_or(&view);
        if let (Some(renderer), Some(camera_buffer)) = (&mut self.renderer, camera_buffer.as_ref())
        {
            let cull = cull_res.as_ref().and_then(|r| r.0.as_ref());
            let ecs = &self.ecs_world;
            let mut compute_callback = |encoder: &mut wgpu::CommandEncoder| {
                if let Some(workloads) = ecs.get_resource::<crate::ComputeWorkloads>() {
                    for workload in workloads.snapshot() {
                        let mut ctx = crate::ComputeWorkloadContext {
                            encoder,
                            device,
                            queue,
                            ecs,
                        };
                        workload.record(&mut ctx);
                    }
                }
            };
            let mut overlay_callback = |encoder: &mut wgpu::CommandEncoder,
                                        depth_view: Option<&wgpu::TextureView>|
             -> Vec<wgpu::CommandBuffer> {
                let start = Instant::now();
                for layer in layer_renderers.iter_mut() {
                    if layer.submission() != crate::OverlaySubmission::MainEncoder {
                        continue;
                    }
                    let ctx = crate::RenderOverlayContext {
                        target_view: main_target,
                        camera_buffer,
                        device,
                        queue,
                        encoder: Some(encoder),
                        ecs,
                        screen_size,
                        depth_view,
                        scene_viewport,
                    };
                    layer.render(ctx);
                }
                d_overlay_main.set(start.elapsed());

                // Main-submit layers record their own command buffers, but
                // those buffers join the scene submission below so the
                // frame still costs a single `queue.submit`.
                let start = Instant::now();
                let mut commands = Vec::new();
                for layer in layer_renderers.iter_mut() {
                    if layer.submission() != crate::OverlaySubmission::MainSubmit {
                        continue;
                    }
                    let ctx = crate::RenderOverlayContext {
                        target_view: &view,
                        camera_buffer,
                        device,
                        queue,
                        encoder: None,
                        ecs,
                        screen_size,
                        depth_view: None,
                        scene_viewport,
                    };
                    commands.extend(layer.render_main_submit(ctx));
                }
                d_overlay_submit.set(start.elapsed());
                commands
            };

            let compute_arg: Option<&mut ignit_renderer::ComputeCallback<'_>> = if has_compute {
                Some(&mut compute_callback)
            } else {
                None
            };

            if let Some(target) = scene_target.as_ref() {
                renderer.render_with_compute_to(
                    target,
                    Some(&view),
                    &scene,
                    device,
                    queue,
                    cull,
                    &dirty_set,
                    Some(&mut overlay_callback),
                    compute_arg,
                );
            } else {
                renderer.render_with_compute(
                    &view,
                    &scene,
                    device,
                    queue,
                    cull,
                    &dirty_set,
                    Some(&mut overlay_callback),
                    compute_arg,
                );
            }
            drop(overlay_callback);
        }
        drop(cull_res);
        let d_overlay_main = d_overlay_main.get();
        let d_overlay_submit = d_overlay_submit.get();

        let renderer_cpu = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.prev_cpu_timings())
            .unwrap_or_default();
        let gpu_ns = self
            .renderer
            .as_ref()
            .map_or([0.0; GPU_TIMESTAMP_COUNT], |renderer| {
                renderer.prev_gpu_ns()
            });

        // Owned-submission layers always run after the main submission.
        let mut d_overlay_layers = d_overlay_submit;
        if self.perf_detail {
            self.overlay_detail
                .resize_with(layer_renderers.len(), OverlayTiming::default);
            for timing in &mut self.overlay_detail {
                timing.draw_ms = 0.0;
                timing.submit_ms = 0.0;
            }
        }
        for (index, layer) in layer_renderers.iter_mut().enumerate() {
            if layer.submission() != crate::OverlaySubmission::MainSubmit {
                continue;
            }
            let timings = layer.take_render_timings();
            if self.perf_detail {
                let timing = &mut self.overlay_detail[index];
                timing.name = layer.debug_name().to_string();
                timing.draw_ms = timings.draw.as_secs_f64() * 1000.0;
                timing.submit_ms = timings.submit.as_secs_f64() * 1000.0;
            }
            layer.finish_main_submit();
        }
        if let Some(camera_buffer) = camera_buffer.as_ref() {
            let t_layers_start = Instant::now();
            for (index, layer) in layer_renderers.iter_mut().enumerate() {
                if layer.submission() != crate::OverlaySubmission::Owned {
                    continue;
                }
                let ctx = crate::RenderOverlayContext {
                    target_view: &view,
                    camera_buffer,
                    device,
                    queue,
                    encoder: None,
                    ecs: &self.ecs_world,
                    screen_size,
                    depth_view: None,
                    scene_viewport,
                };
                layer.render(ctx);
                let timings = layer.take_render_timings();
                if self.perf_detail {
                    let timing = &mut self.overlay_detail[index];
                    timing.name = layer.debug_name().to_string();
                    timing.draw_ms = timings.draw.as_secs_f64() * 1000.0;
                    timing.submit_ms = timings.submit.as_secs_f64() * 1000.0;
                }
            }
            d_overlay_layers += t_layers_start.elapsed();
        }
        drop(layer_renderers);

        Self::register_gpu_complete(lock.queue(), &mut self.gpu_complete_pending);

        let t_present_start = Instant::now();
        lock.queue().present(frame);
        let d_present = t_present_start.elapsed();
        // Ensure submitted-work-done callbacks run even on backends without
        // timestamp queries. This is a non-blocking poll.
        let _ = lock.device().poll(wgpu::PollType::Poll);
        drop(lock);

        // Renderer-only span: everything after update and surface acquisition
        // up to and including present. This intentionally excludes `update`,
        // `surface_acq`, the frame limiter and event-loop gaps; `cdt_ms` is
        // the wall-clock frame period.
        let d_render_total = Instant::now() - t_realize_start;
        let d_surface_acq = t_realize_start - t_start;

        #[cfg(target_os = "android")]
        {
            let cpu_work = d_render_total.saturating_sub(d_present);
            crate::android_performance::report_frame(cpu_work);
        }

        self.frame_timings.set(STAGE_SURFACE_ACQ, d_surface_acq);
        self.frame_timings.set(STAGE_SURFACE_LOCK, d_surface_lock);
        self.frame_timings
            .set(STAGE_SURFACE_ACQUIRE, d_surface_acquire);
        self.frame_timings.set(STAGE_SURFACE_VIEW, d_surface_view);
        self.frame_timings
            .set_ms(STAGE_UPDATE, self.update_timings.total_ms);
        self.frame_timings.set_ms(
            STAGE_UI_EVENTS,
            self.update_timings.ui_events_ms + self.update_timings.ui_schedule_ms,
        );
        self.frame_timings
            .set_ms(STAGE_INPUT, self.update_timings.input_ms);
        self.frame_timings
            .set_ms(STAGE_CORE_SCHEDULE, self.update_timings.core_schedule_ms);
        self.frame_timings
            .set_ms(STAGE_IMPORTER_POLL, self.update_timings.importer_poll_ms);
        self.frame_timings
            .set_ms(STAGE_GAME_SCHEDULE, self.update_timings.game_schedule_ms);
        self.frame_timings
            .set_ms(STAGE_ENGINE_EVENTS, self.update_timings.engine_events_ms);
        self.frame_timings.set(STAGE_REALIZE, d_realize);
        self.frame_timings
            .set(STAGE_REALIZE_CAMERAS, d_realize_cameras);
        self.frame_timings
            .set(STAGE_REALIZE_LIGHTS, d_realize_lights);
        self.frame_timings
            .set(STAGE_REALIZE_MODELS, d_realize_models);
        self.frame_timings.set(STAGE_REALIZE_ENV, d_realize_env);
        self.frame_timings.set(STAGE_STAGGER, d_stagger);
        self.frame_timings.set(STAGE_CULL_EXTRACT, d_cull_extract);
        self.frame_timings
            .set(STAGE_BIND_MODELS, d_bind_group_models);
        self.frame_timings
            .set_ms(STAGE_VOLUMETRICS, renderer_cpu.volumetrics_ms);
        self.frame_timings
            .set_ms(STAGE_SCENE_ENCODE, renderer_cpu.encode_ms);
        self.frame_timings
            .set_ms(STAGE_SCENE_SUBMIT, renderer_cpu.submit_ms);
        self.frame_timings
            .set_ms(STAGE_TIMESTAMP_READBACK, renderer_cpu.timestamp_readback_ms);
        self.frame_timings.set(STAGE_OVERLAY_MAIN, d_overlay_main);
        self.frame_timings
            .set(STAGE_OVERLAY_LAYERS, d_overlay_layers);
        self.frame_timings.set(STAGE_PRESENT, d_present);
        self.frame_timings.set(STAGE_RENDER_TOTAL, d_render_total);
        self.frame_timings
            .set_ms(STAGE_GPU_COMPLETE, self.gpu_complete_ms);
        self.frame_timings.set_gpu(gpu_ns);

        // Publish the timings so debug overlays and systems can read them
        // without going through the log.
        let history = self
            .ecs_world
            .get_resource::<TimingsHistoryConfig>()
            .map(|config| *config)
            .unwrap_or_default();
        let elapsed = self
            .ecs_world
            .get_resource::<TotalTime>()
            .map(|time| time.0)
            .unwrap_or(0.0);
        let cdt_ms = self
            .ecs_world
            .get_resource::<DeltaTime>()
            .map(|delta| delta.0 * 1000.0)
            .unwrap_or(0.0);

        // The deadline is based on the start of this redraw, so acquire,
        // render, present, and this wait together count toward the target
        // period. A frame that already ran long starts the next one
        // immediately.
        let t_frame_limiter_start = Instant::now();
        let frame_limit = self
            .ecs_world
            .get_resource::<crate::RenderSettings>()
            .map(|settings| settings.fps_limit)
            .unwrap_or(self.settings.fps_limit);
        self.frame_limiter
            .wait(t_start, frame_limit, self.vsync_enabled());
        let d_frame_limiter = t_frame_limiter_start.elapsed();
        self.frame_timings.set(STAGE_FRAME_LIMITER, d_frame_limiter);

        let accounted_ms = self.update_timings.total_ms
            + d_surface_acq.as_secs_f64() * 1000.0
            + d_render_total.as_secs_f64() * 1000.0
            + d_frame_limiter.as_secs_f64() * 1000.0;
        self.frame_timings
            .set_ms(STAGE_FRAME_GAP, (cdt_ms - accounted_ms).max(0.0));

        let log_config = self
            .ecs_world
            .get_resource::<PerformanceLogConfig>()
            .map(|config| *config)
            .unwrap_or_default();
        self.sync_performance_csv();

        let sample = if let Some(mut timings) = self.ecs_world.get_resource_mut::<FrameTimings>() {
            let (gpu_supported, gpu_generation) = self
                .renderer
                .as_ref()
                .map(|renderer| {
                    (
                        renderer.gpu_timestamps_supported(),
                        renderer.gpu_timestamp_generation(),
                    )
                })
                .unwrap_or((false, 0));
            timings.update_gpu_timestamp_health(gpu_supported, gpu_generation);
            timings.record_at(&self.frame_timings.durations, elapsed, cdt_ms, history);
            timings.take_window(log_config.console)
        } else {
            None
        };

        let Some(window) = sample else {
            return;
        };

        let counters = if log_config.console || log_config.csv {
            Some(self.take_perf_counter_deltas())
        } else {
            None
        };

        if log_config.console
            && let Some(counters) = counters.as_ref()
        {
            self.log_perf_counters(counters);
        }

        let (visible_overlays, visible_overlay_names) = self.visible_overlay_snapshot();
        let surface_status = self.surface_status;
        let capture = self.capture_snapshot();
        let capture_changes = std::mem::take(&mut self.capture_changes);
        if log_config.csv
            && let Some(recorder) = self.performance_csv.as_mut()
        {
            let fps = self
                .ecs_world
                .get_resource::<FpsStats>()
                .map_or(0, |stats| stats.fps);
            let counters = counters.unwrap_or_default();
            let write_error = recorder
                .write_sample(
                    elapsed,
                    fps,
                    cdt_ms,
                    &window,
                    [
                        counters.shader_modules,
                        counters.pipelines,
                        counters.unique_wgsl,
                        counters.material_hits,
                        counters.material_misses,
                        counters.sky_updates,
                    ],
                    surface_status,
                    visible_overlays,
                    &visible_overlay_names,
                    &capture,
                    capture_changes,
                )
                .err();

            if let Some(error) = write_error {
                warn!("performance CSV: write failed: {error}");
                if let Some(recorder) = self.performance_csv.take() {
                    recorder.finish();
                }
                if let Some(mut config) = self.ecs_world.get_resource_mut::<PerformanceLogConfig>()
                {
                    config.csv = false;
                }
            }
        }

        self.log_perf_detail();
    }

    /// Samples creation/cache counters and returns the deltas since the
    /// previous timing window.
    fn take_perf_counter_deltas(&mut self) -> PerfCounterSnapshot {
        let shader = ignit_shader_core::stats();
        let (material_hits, material_misses) = ignit_model::material_cache_stats();
        let current = PerfCounterSnapshot {
            shader_modules: shader.modules_created,
            unique_wgsl: shader.unique_sources,
            pipelines: ignit_material_shader::pipelines_created(),
            material_hits,
            material_misses,
            sky_updates: ignit_world_environment::dynamic_sky_updates(),
        };
        let deltas = PerfCounterSnapshot {
            shader_modules: current
                .shader_modules
                .saturating_sub(self.perf_counters.shader_modules),
            unique_wgsl: current.unique_wgsl,
            pipelines: current
                .pipelines
                .saturating_sub(self.perf_counters.pipelines),
            material_hits: current
                .material_hits
                .saturating_sub(self.perf_counters.material_hits),
            material_misses: current
                .material_misses
                .saturating_sub(self.perf_counters.material_misses),
            sky_updates: current
                .sky_updates
                .saturating_sub(self.perf_counters.sky_updates),
        };

        self.perf_counters = current;
        deltas
    }

    /// Logs creation/cache counter deltas for the current timing window.
    fn log_perf_counters(&self, deltas: &PerfCounterSnapshot) {
        info!(
            "PERF window: shader_modules=+{} pipelines=+{} unique_wgsl={} material_cache hits=+{} misses=+{} sky_updates=+{}",
            deltas.shader_modules,
            deltas.pipelines,
            deltas.unique_wgsl,
            deltas.material_hits,
            deltas.material_misses,
            deltas.sky_updates,
        );
    }

    fn visible_overlay_snapshot(&self) -> (u64, String) {
        let renderers = self
            .overlay_renderers
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let visible = renderers
            .iter()
            .filter(|renderer| renderer.is_visible(&self.ecs_world))
            .map(|renderer| renderer.debug_name())
            .collect::<Vec<_>>();
        (visible.len() as u64, visible.join("|"))
    }

    fn register_gpu_complete(queue: &wgpu::Queue, pending: &mut VecDeque<Arc<OnceLock<f64>>>) {
        let start = std::time::Instant::now();
        let slot = Arc::new(OnceLock::new());
        let callback_slot = Arc::clone(&slot);
        queue.on_submitted_work_done(move || {
            let _ = callback_slot.set(start.elapsed().as_secs_f64() * 1000.0);
        });
        pending.push_back(slot);
        while pending.len() > 8 {
            pending.pop_front();
        }
    }

    fn poll_gpu_complete(&mut self) {
        while let Some(front) = self.gpu_complete_pending.front() {
            let Some(ms) = front.get().copied() else {
                break;
            };
            self.gpu_complete_ms = ms;
            self.gpu_complete_pending.pop_front();
        }
    }

    fn log_perf_detail(&mut self) {
        if !self.perf_detail {
            return;
        }

        if let Some(profiler) = self.system_profiler.as_ref() {
            let rows = profiler.take_window();
            if !rows.is_empty() {
                let mut line = String::from("PERF systems:");
                for (name, average, last) in rows {
                    line.push_str(&format!(" {name}={average:.3}/{last:.3}ms"));
                }
                info!("{line}");
            }
        }

        if !self.overlay_detail.is_empty() {
            let mut line = String::from("PERF overlays:");
            for overlay in &self.overlay_detail {
                if overlay.events_ms == 0.0 && overlay.draw_ms == 0.0 && overlay.submit_ms == 0.0 {
                    continue;
                }
                line.push_str(&format!(
                    " {} events={:.3} draw={:.3} submit={:.3}ms",
                    overlay.name, overlay.events_ms, overlay.draw_ms, overlay.submit_ms
                ));
            }
            if line != "PERF overlays:" {
                info!("{line}");
            }
        }
    }

    /// Opens or closes the CSV capture when the Performance panel toggles it.
    fn sync_performance_csv(&mut self) {
        let csv_enabled = self
            .ecs_world
            .get_resource::<PerformanceLogConfig>()
            .is_some_and(|config| config.csv);

        if csv_enabled && self.performance_csv.is_none() {
            match PerformanceCsvRecorder::start(
                PERFORMANCE_CSV_PATH,
                self.performance_metadata.as_ref(),
            ) {
                Ok(recorder) => {
                    info!("performance CSV: writing {PERFORMANCE_CSV_PATH}");
                    self.performance_csv = Some(recorder);
                }
                Err(error) => {
                    warn!("performance CSV: failed to open {PERFORMANCE_CSV_PATH}: {error}");
                    if let Some(mut config) =
                        self.ecs_world.get_resource_mut::<PerformanceLogConfig>()
                    {
                        config.csv = false;
                    }
                }
            }
        } else if !csv_enabled && let Some(recorder) = self.performance_csv.take() {
            recorder.finish();
        }
    }

    #[cfg(all(
        feature = "gamepad_gilrs",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    fn receive_controller_inputs(&mut self) {
        let Some(gil) = self.gil.as_mut() else {
            return;
        };
        while let Some(gil_event) = gil.next_event() {
            if let Some(input_event) = InputEvent::convert_gil_event(gil_event) {
                self.input_state.handle_event(input_event);
            }
        }
    }

    fn update(&mut self) -> bool {
        let update_start = std::time::Instant::now();
        let (delta_time, cycle) = self.timer.as_mut().expect("Timer went missing").tick();
        let log_performance = self
            .ecs_world
            .get_resource::<PerformanceLogConfig>()
            .is_some_and(|config| config.console);

        if let Some((total_delta, fps)) = cycle {
            if log_performance {
                info!("FPS: {fps} | TDT: {total_delta}s | CDT: {delta_time}s");
            }
            self.ecs_world.insert_resource(FpsStats {
                fps,
                total_delta_time: total_delta,
                cycle_delta_time: delta_time,
            });
            self.adapt_render_scale(fps.min(u32::MAX as u64) as u32);
        } else {
            // Update cycle_delta_time every frame so the HUD shows the
            // latest per-frame delta even between one-second boundaries.
            if let Some(mut stats) = self.ecs_world.get_resource_mut::<FpsStats>() {
                stats.cycle_delta_time = delta_time;
            }
        }

        // Write frame-computed engine state into the ECS world
        self.ecs_world.insert_resource(DeltaTime(delta_time));

        // ── Process overlay UI events BEFORE game systems ───────────
        // Layer renderers that need per-frame event work declare pointer and
        // keyboard capture before the game sees touch/wheel/text input.
        if let Some(mut capture) = self.ecs_world.get_resource_mut::<InputCapture>() {
            capture.clear();
        }

        let t_ui_events_start = std::time::Instant::now();
        {
            let mut layer_renderers = self.overlay_renderers.lock().unwrap();
            if self.perf_detail {
                self.overlay_detail
                    .resize_with(layer_renderers.len(), OverlayTiming::default);
                for (index, renderer) in layer_renderers.iter_mut().enumerate() {
                    let start = std::time::Instant::now();
                    renderer.process_events(&mut self.ecs_world);
                    let timing = &mut self.overlay_detail[index];
                    timing.name = renderer.debug_name().to_string();
                    timing.events_ms = start.elapsed().as_secs_f64() * 1000.0;
                }
            } else {
                for renderer in layer_renderers.iter_mut() {
                    renderer.process_events(&mut self.ecs_world);
                }
            }
        }
        self.update_timings.ui_events_ms = t_ui_events_start.elapsed().as_secs_f64() * 1000.0;

        let t_input_start = std::time::Instant::now();

        #[cfg(all(
            feature = "gamepad_input_poll",
            not(any(target_os = "android", target_os = "ios"))
        ))]
        // Poll gamepads BEFORE UI processing so UI and game see this frame's
        // stick/button state instead of last frame's.
        self.receive_controller_inputs();

        #[cfg(all(feature = "gamepad_input_poll", target_os = "ios"))]
        for input_event in self.ios_gamepad.poll() {
            self.input_state.handle_event(input_event);
        }

        // Run core schedule (timing, frame counter)
        let t_core_schedule_start = std::time::Instant::now();
        self.core_schedule.run(&mut self.ecs_world);
        self.update_timings.core_schedule_ms =
            t_core_schedule_start.elapsed().as_secs_f64() * 1000.0;

        // Snapshot gamepad controls for the generic quick menu before any
        // captured input is masked from the gameplay snapshot.
        {
            let pressed = |button: GamepadButton| {
                self.input_state
                    .button_state_any(&InputButton::Gamepad(button))
                    .map(|(_, pressed)| pressed)
                    .unwrap_or(false)
            };
            let (_, stick) = self
                .input_state
                .view_vector(Some(&InputAxis::GamepadLeftStick));
            self.ecs_world.insert_resource(UiGamepadInput {
                left_bumper: pressed(GamepadButton::LeftTrigger),
                right_bumper: pressed(GamepadButton::RightTrigger),
                dpad_up: pressed(GamepadButton::DPadUp),
                dpad_down: pressed(GamepadButton::DPadDown),
                dpad_left: pressed(GamepadButton::DPadLeft),
                dpad_right: pressed(GamepadButton::DPadRight),
                south: pressed(GamepadButton::South),
                east: pressed(GamepadButton::East),
                north: pressed(GamepadButton::North),
                west: pressed(GamepadButton::West),
                start: pressed(GamepadButton::Start),
                // InputState stores gamepad sticks as (forward/up, right).
                left_stick: [stick.y as f32, stick.x as f32],
            });
        }

        // UI phase: reconcile, style, layout, hit-test, focus, events, draw
        // list. This runs after the core schedule (so `TotalTime` is current)
        // and before deferred game input and the game schedule.
        let t_ui_schedule_start = std::time::Instant::now();
        self.ui_schedule.run(&mut self.ecs_world);
        self.update_timings.ui_schedule_ms = t_ui_schedule_start.elapsed().as_secs_f64() * 1000.0;
        if self.ui_schedule.system_count() == 0
            && let Some(mut queue) = self.ecs_world.get_resource_mut::<WindowEventQueue>()
        {
            // No UI phase consumer registered; keep the queue bounded.
            queue.drain();
        }

        // ── Process deferred game touch input ───────────────────────
        // Touches were deferred in window_event() so the UI phase can declare
        // pointer capture before the game sees them.
        let generic_capture = self
            .ecs_world
            .get_resource::<ignit_ecs_bridge::InputCapture>()
            .map(|capture| (*capture).clone())
            .unwrap_or_default();
        let deferred = std::mem::take(&mut self.deferred_touches);
        for touch in deferred {
            if generic_capture.captures_touch(touch.id) {
                let game_phases =
                    touch.phase == TouchPhase::Started || touch.phase == TouchPhase::Moved;
                if game_phases && self.input_state.touch_position(touch.id).is_some() {
                    // Touch leaked through before capture was known —
                    // synthesise a Cancelled so the game releases the finger.
                    self.input_state.handle_event(InputEvent::Touch {
                        device_id: touch.device_id,
                        phase: TouchPhase::Cancelled,
                        location: touch.location,
                        id: touch.id,
                        force: touch.force,
                    });
                }
                if game_phases {
                    continue;
                }
                // Ended/Cancelled forwarded to clear game-input state.
            }

            self.input_state.handle_event(InputEvent::Touch {
                device_id: touch.device_id,
                phase: touch.phase,
                location: touch.location,
                id: touch.id,
                force: touch.force,
            });
        }

        // ── Process deferred game wheel input ───────────────────────
        let wheel_captured = generic_capture.wheel;
        let deferred_wheels = std::mem::take(&mut self.deferred_wheels);

        if !wheel_captured {
            for wheel in deferred_wheels {
                self.input_state.handle_event(InputEvent::MouseWheel {
                    device_id: wheel.device_id,
                    delta: wheel.delta,
                    phase: wheel.phase,
                });
            }
        }

        // A focused text field owns all game keyboard input. Clear the live
        // input state after all event sources have been polled so typing
        // cannot also move the player or camera.
        if generic_capture.text && !generic_capture.modal {
            self.input_state.clear();
        }
        let mut snapshot = self.input_state.take_snapshot();
        if generic_capture.modal {
            snapshot.clear();
        } else if generic_capture.gamepad {
            snapshot.clear_gamepad();
        }

        // Snapshot input state AFTER deferred touches and UI capture are
        // processed so game systems see the current frame's data and masks.
        self.ecs_world.insert_resource(InputSnapshot(snapshot));
        self.update_timings.input_ms = t_input_start.elapsed().as_secs_f64() * 1000.0;

        // Poll importer for completed glTF imports
        let t_importer_poll_start = std::time::Instant::now();
        crate::systems::sys_poll_importer(&mut self.ecs_world);
        self.update_timings.importer_poll_ms =
            t_importer_poll_start.elapsed().as_secs_f64() * 1000.0;

        // Run game schedule (user systems). Pass the accumulated game time
        // so systems marked with a desired interval (low priority) are
        // throttled against TotalTime instead of running every frame.
        let now_secs = self
            .ecs_world
            .get_resource::<TotalTime>()
            .map(|t| t.0)
            .unwrap_or(0.0);
        let t_game_schedule_start = std::time::Instant::now();
        self.game_schedule
            .run_with_time(&mut self.ecs_world, now_secs);
        self.update_timings.game_schedule_ms =
            t_game_schedule_start.elapsed().as_secs_f64() * 1000.0;

        // Process engine events
        let t_engine_events_start = std::time::Instant::now();
        let exit_requested = self.process_engine_events();
        self.update_timings.engine_events_ms =
            t_engine_events_start.elapsed().as_secs_f64() * 1000.0;

        // Apply the cursor the UI phase (or a game system) requested. This
        // runs after the game schedule so gameplay can override the UI.
        if let AppState::Ready(ctx) = &self.state {
            let ctx = Arc::clone(ctx);
            self.sync_cursor_icon(&ctx);
        }

        self.input_state.reset_deltas();
        self.update_timings.total_ms = update_start.elapsed().as_secs_f64() * 1000.0;

        exit_requested
    }

    /// Desired grab state, preferring the ECS resource when present so direct
    /// writes to [`CursorGrabState`] are honoured.
    fn desired_cursor_grab(&self) -> bool {
        self.ecs_world
            .get_resource::<CursorGrabState>()
            .map(|state| state.0)
            .unwrap_or(self.cursor_grab_desired)
    }

    /// Apply the desired cursor grab if the pointer is over the window.
    ///
    /// Wayland's pointer-constraints protocol allows only one constraint per
    /// surface, and winit's Wayland backend can desynchronise its grab
    /// bookkeeping when a grab is requested while no pointer is over the
    /// surface. Defer until `CursorEntered` in that case.
    fn sync_cursor_grab(&mut self, ctx: &Arc<Mutex<AppContext>>) {
        if !self.pointer_over_window || !self.window_focused {
            return;
        }

        let grabbed = self.desired_cursor_grab();
        let mode = if grabbed {
            CursorGrabMode::Confined
        } else {
            CursorGrabMode::None
        };

        let lock = ctx_lock!(ctx);
        apply_cursor_grab(lock.window(), mode);
        lock.window().set_cursor_visible(!grabbed);
    }

    /// Push the hovered UI cursor to the window.
    ///
    /// The UI phase publishes its cursor through [`InputCapture::cursor`];
    /// games may set the same field from a game system. `None` means nothing
    /// asked for a custom cursor, so the platform default is restored.
    fn sync_cursor_icon(&mut self, ctx: &Arc<Mutex<AppContext>>) {
        let desired = self
            .ecs_world
            .get_resource::<InputCapture>()
            .and_then(|capture| capture.cursor)
            .unwrap_or_default();
        if desired == self.last_cursor_icon {
            return;
        }
        self.last_cursor_icon = desired;
        ctx_lock!(ctx).window().set_cursor(desired.to_winit());
    }

    /// Restore the platform default cursor, e.g. when the pointer leaves the
    /// window while it still hovered a resize edge.
    fn reset_cursor_icon(&mut self, window: &winit::window::Window) {
        if self.last_cursor_icon == CursorIcon::Default {
            return;
        }
        self.last_cursor_icon = CursorIcon::Default;
        window.set_cursor(winit::window::CursorIcon::Default);
    }

    fn process_engine_events(&mut self) -> bool {
        let ctx = match &self.state {
            AppState::Ready(ctx) => ctx.clone(),
            _ => {
                debug!(
                    "App in invalid state ({:?}), skipping engine events!",
                    self.state
                );
                return false;
            }
        };

        let events = match self.ecs_world.get_resource_mut::<EngineEvents>() {
            Some(mut e) => e.drain(),
            None => return false,
        };

        let mut exit_requested = false;
        for event in events {
            match event {
                EngineEvent::CursorGrabbed(grab) => {
                    self.cursor_grab_desired = grab;
                    self.sync_cursor_grab(&ctx);
                }
                EngineEvent::CursorVisible(visible) => {
                    ctx_lock!(ctx).window().set_cursor_visible(visible);
                }
                EngineEvent::RequestClose => {
                    if self.module.handle_close_request(&mut self.ecs_world) {
                        info!("App closure deferred by module");
                    } else {
                        warn!("App closure was requested!");
                        exit_requested = true;
                    }
                }
                EngineEvent::ForceClose { exit_code } => {
                    warn!("Force app closure was requested with exit code {exit_code}!");
                    std::process::exit(exit_code);
                }
                EngineEvent::RequestRedraw => {
                    ctx_lock!(ctx).window().request_redraw();
                }
            }
        }

        exit_requested
    }

    fn exit(&mut self, event_loop: &ActiveEventLoop) {
        // Clean exit: drop any persisted state so the next launch is fresh.
        if let Some(recorder) = self.performance_csv.take() {
            recorder.finish();
        }

        // A queued redraw can still run after `exit()`. Clear the switch so
        // `sync_performance_csv` does not reopen (and truncate) the file on the
        // way out.
        if let Some(mut config) = self.ecs_world.get_resource_mut::<PerformanceLogConfig>() {
            config.csv = false;
        }

        self.module.clear_state(&mut self.ecs_world);
        event_loop.exit();
    }
}

impl ApplicationHandler for ModuleRuntime {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !matches!(self.state, AppState::Starting | AppState::Paused(_)) {
            debug!(
                "Attempting to resume while not in required state! (State: {:?})",
                self.state
            );
        }

        debug!("Resuming app ...");

        // Reuse the existing context (window/device/queue) when resuming from
        // a pause, so we don't create a second window or rebuild the GPU
        // device. The surface (dropped on suspend) is recreated below. Only
        // build a fresh context on the first start.
        let (ctx, config) = match std::mem::replace(&mut self.state, AppState::Starting) {
            AppState::Paused(ctx) => {
                // Resume: the surface was dropped on suspend, so rebuild it
                // against the (recreated) native window. Creating a second
                // surface from the same window crashes on Android, which is why
                // this only happens here and not on first start.
                let config = {
                    let mut ctx_guard = ctx_lock!(ctx);
                    ctx_guard.recreate_surface(self.vsync_enabled(), self.settings.present_mode)
                };
                (ctx, config)
            }
            _ => match AppContext::new(event_loop, &self.settings) {
                Ok(ctx) => {
                    let config = ctx.make_surface_configuration(
                        self.vsync_enabled(),
                        self.settings.present_mode,
                    );
                    (Arc::new(Mutex::new(ctx)), config)
                }
                Err(e) => {
                    error!("Critical error: Failed to acquire context while resuming app: {e:?}");
                    self.state = AppState::Starting;
                    return;
                }
            },
        };

        {
            let ctx_guard = ctx.lock().expect("Mutex failure");
            self.update_display_info(ctx_guard.window(), &config);
        }
        info!(
            "Display: window={}x{} surface={}x{} scale_factor={:.3} refresh_mhz={:?} present={:?} latency={}",
            self.window_size.x,
            self.window_size.y,
            self.surface_size.x,
            self.surface_size.y,
            self.scale_factor,
            self.refresh_rate_mhz,
            self.present_mode,
            self.frame_latency,
        );

        self.state = AppState::Ready(ctx);

        self.timer = Some(Timer::new());
        self.gpu_complete_pending.clear();
        self.gpu_complete_ms = 0.0;
        // The window's cursor resets with the surface/window; forget the last
        // icon so the next update re-applies whatever the UI requests.
        self.last_cursor_icon = CursorIcon::Default;

        if let AppState::Ready(ctx_arc) = &self.state {
            let ctx_guard = ctx_lock!(ctx_arc);

            self.ecs_world
                .insert_resource(DeviceResource(Arc::new(ctx_guard.device().clone())));
            self.ecs_world
                .insert_resource(QueueResource(Arc::new(ctx_guard.queue().clone())));
            self.ecs_world
                .insert_resource(AdapterResource(Arc::new(ctx_guard.adapter().clone())));
            self.ecs_world
                .insert_resource(crate::systems::skinning::ComputeSkinning::new(
                    ctx_guard.device(),
                ));
            self.ecs_world
                .insert_resource(SurfaceFormatResource(config.format));
            self.ecs_world.insert_resource(WindowEventQueue::default());
            self.ecs_world
                .insert_resource(WindowScaleFactor(self.scale_factor));
            self.ecs_world.insert_resource(InputCapture::default());
            self.ecs_world.insert_resource(InputModifiers::default());

            // Initialize import pipeline resources
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::ImportQueueResource::default());
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::ImporterResource::new(4));
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::MeshCacheResource::default());
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::MaterialCacheResource::default());
            self.ecs_world
                .insert_resource(ignit_ecs_bridge::PipelineCacheResource::default());

            // Runtime renderer controls. Modules may replace this resource
            // during setup to choose different startup values.
            if self
                .ecs_world
                .get_resource::<crate::RenderSettings>()
                .is_none()
            {
                self.ecs_world.insert_resource(crate::RenderSettings {
                    render_scale: self.settings.render_scale,
                    adaptive_render_scale: self.settings.adaptive_render_scale,
                    target_fps: self.settings.target_fps,
                    fps_limit: self.settings.fps_limit,
                    vsync_enabled: self.settings.vsync_enabled,
                    min_render_scale: self.settings.min_render_scale,
                    max_render_scale: self.settings.max_render_scale,
                    anti_aliasing: self.settings.anti_aliasing,
                    smaa_quality: self.settings.smaa_quality,
                    debug_view: ignit_renderer::DebugView::Off,
                    debug_overview: false,
                    debug_channels: ignit_renderer::DebugChannels::RGB,
                    debug_exposure: 1.0,
                    debug_bloom_mip: 0,
                    debug_volume_slice: 0,
                    debug_shadow_layer: 0,
                    debug_point_face: 0,
                    exposure: self.settings.exposure,
                    bloom_enabled: self.settings.bloom_enabled,
                    bloom_threshold: self.settings.bloom_threshold,
                    bloom_intensity: self.settings.bloom_intensity,
                    light_glare: self.settings.light_glare,
                    contrast: self.settings.contrast,
                    deferred_enabled: self.settings.deferred_enabled,
                    reflections_enabled: self.settings.reflections_enabled,
                    reflection_intensity: self.settings.reflection_intensity,
                    dither: self.settings.dither,
                    glare_stars: self.settings.glare_stars,
                    glare_star_arms: self.settings.glare_star_arms,
                    glare_star_inner: self.settings.glare_star_inner,
                    glare_star_outer: self.settings.glare_star_outer,
                    glare_star_length: self.settings.glare_star_length,
                });
            }

            // Create renderer at the scaled internal resolution. The surface
            // remains at its native size and the tonemap/AA pass upscales.
            let surface_resolution = cgmath::Vector2::new(config.width, config.height);
            let render_scale = self
                .ecs_world
                .get_resource::<crate::RenderSettings>()
                .map(|settings| settings.render_scale)
                .unwrap_or(1.0);
            let render_resolution = scaled_resolution(surface_resolution, render_scale);
            // Reflections subtract the full-precision specular term from the
            // scene color, so keep that target in `Rgba16Float` while they are
            // on. A 6-bit `Rg11b10Ufloat` base would leave a moon/star-shaped
            // residual where the exact term is removed.
            let scene_color_format = if self.settings.reflections_enabled {
                ignit_renderer::SCENE_COLOR_FORMAT
            } else {
                ignit_renderer::preferred_scene_color_format(ctx_guard.device().features())
            };
            self.renderer = Some(ignit_renderer::Renderer::new_with_scene_color_format(
                config.format,
                render_resolution,
                ctx_guard.device(),
                ctx_guard.queue(),
                scene_color_format,
            ));
            info!("Renderer scene color format: {scene_color_format:?}");
            self.ecs_world
                .insert_resource(SceneColorFormatResource(scene_color_format));
            if let Some(renderer) = &mut self.renderer {
                renderer.set_surface_resolution(surface_resolution);
            }

            // Apply the app's scene anti-aliasing mode.
            if let Some(renderer) = &mut self.renderer {
                renderer.set_anti_aliasing(self.settings.anti_aliasing);
                renderer.set_smaa_quality(self.settings.smaa_quality);
            }

            // Enable shadows with default settings
            if let Some(renderer) = &mut self.renderer {
                renderer.enable_shadows(
                    ctx_guard.device(),
                    ctx_guard.queue(),
                    16,   // max shadow slots
                    2048, // shadow map resolution
                );
            }

            // Call Module::setup() and build game schedule
            if !self.module_setup_done {
                // Register all shader node libraries with the global registry
                // before any shader assembly occurs.
                ignit_shader_preprocessor::register_global_library(
                    &ignit_shader_math::math_library(),
                )
                .expect("failed to register math library");
                ignit_shader_preprocessor::register_global_library(
                    &ignit_shader_engine::engine_library(),
                )
                .expect("failed to register engine library");
                ignit_shader_preprocessor::register_global_library(
                    &ignit_shader_pbr::pbr_library(),
                )
                .expect("failed to register PBR library");
                ignit_shader_preprocessor::register_global_library(
                    &ignit_world_environment::world_environment_library(),
                )
                .expect("failed to register world-environment library");

                let systems =
                    self.module
                        .setup(&mut self.ecs_world, ctx_guard.device(), ctx_guard.queue());
                for system in systems {
                    if let Some(profiler) = self.system_profiler.as_ref() {
                        self.game_schedule
                            .add_system_boxed(Box::new(TimedSystem::new(
                                system,
                                Arc::clone(profiler),
                            )));
                    } else {
                        self.game_schedule.add_system_boxed(system);
                    }
                }

                // Let the module register overlay renderers with the runtime.
                {
                    let mut layer_renderers = self.overlay_renderers.lock().unwrap();
                    self.module
                        .register_overlays(&mut self.ecs_world, &mut layer_renderers);
                }

                // Collect the pre-game UI phase. It runs with `&mut World`
                // after the core schedule and before the game schedule.
                let ui_systems = self.module.ui_systems(&mut self.ecs_world);
                for system in ui_systems {
                    self.ui_schedule.add_system(system);
                }

                // Register engine-level systems
                // (sys_poll_importer is called directly in update() since it takes &mut World)

                self.module_setup_done = true;
                info!(
                    "Module setup complete, game schedule has {} systems",
                    self.game_schedule.system_count()
                );

                // Restore any persisted state (only runs once on a fresh
                // process start, since setup is guarded by module_setup_done).
                self.module.restore_state(&mut self.ecs_world);
            }

            // Capture the hardware/display/renderer state for this run. This
            // is logged once and written as a sidecar next to the CSV.
            {
                let overlays = {
                    let renderers = self
                        .overlay_renderers
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    renderers
                        .iter()
                        .map(|renderer| {
                            (
                                renderer.debug_name().to_string(),
                                renderer.is_visible(&self.ecs_world),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let metadata = crate::performance_metadata::collect(
                    &self.settings,
                    &self.ecs_world,
                    &ctx_guard,
                    &config,
                    &overlays,
                );
                crate::performance_metadata::log(&metadata);
                self.performance_metadata = Some(metadata);
            }

            // Auto-grab cursor if configured. Only apply it when the pointer
            // is already over the surface; otherwise `CursorEntered` /
            // `Focused(true)` re-applies it once winit can create a valid
            // pointer constraint (see `sync_cursor_grab`).
            if let Some(config) = self.ecs_world.get_resource::<CursorGrabConfig>()
                && config.0
            {
                self.cursor_grab_desired = true;
                if self.pointer_over_window {
                    apply_cursor_grab(ctx_guard.window(), CursorGrabMode::Confined);
                    ctx_guard.window().set_cursor_visible(false);
                }
            }

            // Seed the input surface size immediately: mouse-delta
            // normalization (and touch-gesture zones) depend on
            // `InputState::surface_size`, which otherwise is only set by a
            // WindowEvent::Resized. If the platform never delivers an
            // initial resize, mouse deltas would arrive as raw, unnormalized
            // pixel counts (wildly wrong sensitivity).
            if config.width > 0 && config.height > 0 {
                self.input_state
                    .surface_resize(winit::dpi::PhysicalSize::new(config.width, config.height));
            }

            // After a suspend→resume (e.g. Android rotation), the surface is
            // recreated with the new native-window dimensions but the camera's
            // aspect ratio still holds the old value.  Sync it now so the
            // projection matches the fresh surface.
            let new_aspect = config.width as f32 / config.height as f32;
            if let Some(active_camera) = self.ecs_world.get_resource::<ActiveCamera>() {
                let eid = active_camera.0.index;
                if let Some(desc_store) =
                    self.ecs_world.get_component_store_mut::<CameraDescriptor>()
                    && let Some(idx) = desc_store.sparse.get(eid).copied().flatten()
                {
                    desc_store.get_mut_store().components[idx].aspect = new_aspect;
                }
                if let Some(dirty_store) = self.ecs_world.get_component_store_mut::<CameraDirty>()
                    && let Some(idx) = dirty_store.sparse.get(eid).copied().flatten()
                {
                    dirty_store.get_mut_store().components[idx].0 = true;
                }
            }
            self.ecs_world
                .insert_resource(WindowSize(cgmath::Vector2::new(
                    config.width,
                    config.height,
                )));
        }

        info!("App resumed.");
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if !matches!(self.state, AppState::Ready { .. }) {
            debug!(
                "Attempting to suspend while not in ready state! (State: {:?})",
                self.state
            );
        }

        self.module.save_state(&mut self.ecs_world);

        // Move the context into `Paused` (keeping the window/device/queue
        // alive) but drop the GPU surface and renderer, which reference the
        // native window that Android destroys on suspend. They are recreated
        // on resume.
        self.state = match std::mem::replace(&mut self.state, AppState::Starting) {
            AppState::Ready(ctx) => {
                ctx_lock!(ctx).drop_surface();
                self.renderer = None;
                AppState::Paused(ctx)
            }
            other => other,
        };
        info!("App suspended!");
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let ctx = match &self.state {
            AppState::Ready(ctx) => ctx.clone(),
            _ => {
                debug!(
                    "App in invalid state ({:?}), skipping window events!",
                    self.state
                );
                return;
            }
        };

        // Android Back: always forwarded to the input system so apps can use
        // single back actions. Additionally, when configured, N consecutive
        // presses within `back_exit_window` quit the app.
        if self.settings.back_presses_to_exit > 0
            && let WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } = &event
            && event.logical_key == Key::Named(NamedKey::BrowserBack)
            && event.state == ElementState::Pressed
            && !event.repeat
        {
            let now = std::time::Instant::now();
            let within_window = self
                .last_back_press
                .map(|t| now.duration_since(t) <= self.settings.back_exit_window)
                .unwrap_or(false);
            self.back_press_count = if within_window {
                self.back_press_count.saturating_add(1)
            } else {
                1
            };
            self.last_back_press = Some(now);

            if self.back_press_count >= self.settings.back_presses_to_exit {
                info!(
                    "Back pressed {} times within window; exiting",
                    self.back_press_count
                );
                self.exit(event_loop);
                return;
            }
        }

        // Forward UI-relevant events to the generic UI phase.
        {
            use ignit_ecs_bridge::WindowEvent as UiWindowEvent;
            let scale = ctx_lock!(ctx).window().scale_factor();
            if let Some(mut scale_factor) = self.ecs_world.get_resource_mut::<WindowScaleFactor>() {
                scale_factor.0 = scale;
            }
            if let Some(mut queue) = self.ecs_world.get_resource_mut::<WindowEventQueue>() {
                queue.scale_factor = scale;
                match &event {
                    WindowEvent::CursorMoved { position, .. } => {
                        queue.push(UiWindowEvent::CursorMoved {
                            position: *position,
                        });
                    }
                    WindowEvent::MouseInput { state, button, .. } => {
                        queue.push(UiWindowEvent::MouseInput {
                            state: *state,
                            button: *button,
                        });
                    }
                    WindowEvent::MouseWheel { delta, .. } => {
                        queue.push(UiWindowEvent::MouseWheel { delta: *delta });
                    }
                    WindowEvent::KeyboardInput {
                        event,
                        is_synthetic,
                        ..
                    } => {
                        queue.push(UiWindowEvent::KeyboardInput {
                            event: event.clone(),
                            is_synthetic: *is_synthetic,
                        });
                    }
                    WindowEvent::ModifiersChanged(mods) => {
                        if let Some(mut modifiers) =
                            self.ecs_world.get_resource_mut::<InputModifiers>()
                        {
                            modifiers.0 = mods.state();
                        }
                        queue.push(UiWindowEvent::ModifiersChanged(mods.state()));
                    }
                    WindowEvent::Resized(size) => {
                        queue.push(UiWindowEvent::Resized(*size));
                    }
                    WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                        queue.push(UiWindowEvent::ScaleFactorChanged(*scale_factor));
                    }
                    WindowEvent::Focused(focused) => {
                        queue.push(UiWindowEvent::Focused(*focused));
                    }
                    WindowEvent::Touch(touch) => {
                        queue.push(UiWindowEvent::Touch(*touch));
                    }
                    WindowEvent::Ime(ime) => {
                        queue.push(UiWindowEvent::Ime(ime.clone()));
                    }
                    WindowEvent::RedrawRequested => {}
                    _ => {}
                }
            }
        }

        // Keep the OS-level cursor grab in sync with focus, while treating
        // `CursorGrabState` as the *desired* state (owned by CursorToggle/Alt)
        // rather than a snapshot of the OS grab:
        //   focus lost  -> release the grab + show the cursor so the
        //                  compositor doesn't keep pointer constraints
        //                  active, but leave the desired state untouched;
        //   focus gained -> re-apply the desired grab. Without this, mouse
        //                  look stays dead after any alt-tab or an
        //                  unfocused startup: on Wayland mouse-motion device
        //                  events only flow while a pointer constraint is
        //                  active, and nothing else re-acquired it.
        //
        // Re-application is deferred until the pointer is over the surface
        // (`CursorEntered`) if it left while the window was unfocused.
        match event {
            WindowEvent::Focused(false) => {
                self.window_focused = false;
                // The OS does not guarantee a release event for keys or
                // mouse buttons held when focus moves elsewhere. Drop the
                // live state so a held key cannot stay pressed indefinitely
                // (e.g. continuous movement after alt-tab).
                self.input_state.clear();
                self.deferred_touches.clear();
                self.deferred_wheels.clear();
                if let Some(mut modifiers) = self.ecs_world.get_resource_mut::<InputModifiers>() {
                    modifiers.0 = winit::keyboard::ModifiersState::empty();
                }
                let lock = ctx_lock!(ctx);
                apply_cursor_grab(lock.window(), CursorGrabMode::None);
                lock.window().set_cursor_visible(true);
                self.reset_cursor_icon(lock.window());
            }
            WindowEvent::Focused(true) => {
                self.window_focused = true;
                if self.desired_cursor_grab() {
                    self.sync_cursor_grab(&ctx);
                }
            }
            _ => {}
        }

        // Clicking back into the window is an explicit request to interact with
        // the app. Re-apply a desired grab here because some compositors drop
        // the pointer constraint while the window is unfocused and do not
        // re-acquire it on focus alone.
        if matches!(
            &event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
        ) {
            self.pointer_over_window = true;
            self.window_focused = true;
            if self.desired_cursor_grab() {
                self.sync_cursor_grab(&ctx);
            }
        }

        let input_event = match event {
            WindowEvent::CloseRequested => {
                if self.module.handle_close_request(&mut self.ecs_world) {
                    info!("App shutdown deferred by module");
                    return;
                }
                info!("App shutdown requested!");
                self.exit(event_loop);
                return;
            }
            WindowEvent::RedrawRequested => {
                if self.update() {
                    info!("App shutdown requested!");
                    self.exit(event_loop);
                    return;
                }
                self.redraw();

                #[cfg(feature = "auto_request_redraw")]
                ctx_lock!(ctx).window().request_redraw();

                None
            }
            WindowEvent::KeyboardInput {
                device_id,
                event,
                is_synthetic,
            } => Some(InputEvent::KeyboardButton {
                device_id,
                event,
                is_synthetic,
            }),
            WindowEvent::MouseInput {
                device_id,
                state,
                button,
            } => Some(InputEvent::MouseButton {
                device_id,
                state,
                button,
            }),
            WindowEvent::MouseWheel {
                device_id,
                delta,
                phase,
            } => {
                // Deferred until the UI phase has decided whether it captured it.
                self.deferred_wheels.push(DeferredWheel {
                    device_id,
                    delta,
                    phase,
                });
                None
            }
            WindowEvent::Touch(touch) => {
                // Game-input processing is deferred to update() — see
                // `deferred_touches`. By the time those touches are processed,
                // the UI phase has published which touches it captured.
                self.deferred_touches.push(touch);
                None
            }
            WindowEvent::CursorEntered { .. } => {
                self.pointer_over_window = true;
                self.sync_cursor_grab(&ctx);
                None
            }
            WindowEvent::CursorLeft { .. } => {
                // Keep the desired grab state; re-apply on the next enter.
                self.pointer_over_window = false;
                let lock = ctx_lock!(ctx);
                self.reset_cursor_icon(lock.window());
                None
            }
            WindowEvent::CursorMoved {
                device_id,
                position,
            } => {
                if let Some(mut pos) = self.ecs_world.get_resource_mut::<CursorPosition>() {
                    pos.0 = cgmath::Vector2::new(position.x, position.y);
                }
                Some(InputEvent::MouseMovedPosition {
                    device_id,
                    position,
                })
            }
            WindowEvent::Resized(new_size) => {
                if new_size.width == 0 || new_size.height == 0 {
                    return;
                }

                let ctx_lock = ctx_lock!(ctx);
                let configuration = ctx_lock
                    .make_surface_configuration(self.vsync_enabled(), self.settings.present_mode);
                ctx_lock.reconfigure_surface(&configuration);
                self.update_display_info(ctx_lock.window(), &configuration);
                self.last_vsync = self.vsync_enabled();
                self.apply_surface_size(&ctx_lock, new_size);

                None
            }
            _ => None,
        };

        if let Some(input_event) = input_event {
            self.input_state.handle_event(input_event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        device_id: DeviceId,
        device_event: DeviceEvent,
    ) {
        if !matches!(&self.state, AppState::Ready(_)) {
            debug!(
                "App in invalid state ({:?}), skipping device events!",
                self.state
            );
            return;
        }

        if let Some(input_event) = InputEvent::convert_device_event(device_id, device_event) {
            self.input_state.handle_event(input_event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(step: f64) -> [f64; GPU_TIMESTAMP_COUNT] {
        std::array::from_fn(|index| index as f64 * step)
    }

    #[test]
    fn gpu_stages_are_built_from_timestamp_pairs() {
        let mut scratch = FrameStageScratch::new();
        scratch.set_gpu(sample(1_000_000.0));

        assert_eq!(scratch.durations[STAGE_GPU_SHADOW], 1.0);
        assert_eq!(scratch.durations[STAGE_GPU_REFLECTIONS], 1.0);
        assert_eq!(scratch.durations[STAGE_GPU_MODELS], 1.0);
        assert_eq!(scratch.durations[STAGE_GPU_SCENE_TOTAL], 8.0);
        assert_eq!(scratch.durations[STAGE_GPU_AA], 1.0);
    }

    #[test]
    fn reversed_timestamp_pairs_keep_the_previous_stage_values() {
        let mut scratch = FrameStageScratch::new();
        scratch.set_gpu(sample(1_000_000.0));
        let before = scratch.durations[STAGE_GPU_MODELS];

        let mut reversed = sample(1_000_000.0);
        reversed.reverse();
        scratch.set_gpu(reversed);

        assert_eq!(scratch.durations[STAGE_GPU_MODELS], before);
        assert_eq!(scratch.durations[STAGE_GPU_SHADOW], before);
        assert!(
            scratch.durations[STAGE_GPU_SHADOW..]
                .iter()
                .all(|value| value.is_finite() && *value >= 0.0)
        );
    }

    #[test]
    fn oversized_timestamp_pairs_do_not_overwrite_stage_values() {
        let mut scratch = FrameStageScratch::new();
        scratch.set_gpu(std::array::from_fn(|index| index as f64 * 1.0e12));

        assert_eq!(scratch.durations[STAGE_GPU_SHADOW], 0.0);
        assert_eq!(scratch.durations[STAGE_GPU_SCENE_TOTAL], 0.0);
    }

    #[test]
    fn suboptimal_streak_recreates_the_swapchain_once() {
        let mut recovery = SurfaceRecovery::default();

        for _ in 0..SUBOPTIMAL_RECOVERY_STREAK - 1 {
            recovery.on_suboptimal();
            assert_eq!(recovery.take_pending(), None);
        }
        recovery.on_suboptimal();
        assert_eq!(
            recovery.take_pending(),
            Some(SurfaceReconfigure::Suboptimal)
        );
        assert_eq!(recovery.take_pending(), None);

        // A recovery that did not help must not recreate the swapchain again.
        for _ in 0..SUBOPTIMAL_RECOVERY_STREAK * 3 {
            recovery.on_suboptimal();
            assert_eq!(recovery.take_pending(), None);
        }
    }

    #[test]
    fn sustained_success_re_arms_recovery() {
        let mut recovery = SurfaceRecovery::default();
        for _ in 0..SUBOPTIMAL_RECOVERY_STREAK {
            recovery.on_suboptimal();
        }
        assert_eq!(
            recovery.take_pending(),
            Some(SurfaceReconfigure::Suboptimal)
        );

        assert!(recovery.on_success(), "the episode ends on a healthy frame");
        assert!(!recovery.on_success(), "the episode only ends once");

        // Recovery is re-armed only after a sustained healthy run.
        for _ in 0..SURFACE_RECOVERY_REARM_FRAMES - 1 {
            recovery.on_success();
        }
        for _ in 0..SUBOPTIMAL_RECOVERY_STREAK - 1 {
            recovery.on_suboptimal();
            assert_eq!(recovery.take_pending(), None);
        }
        recovery.on_suboptimal();
        assert_eq!(
            recovery.take_pending(),
            Some(SurfaceReconfigure::Suboptimal)
        );
    }

    #[test]
    fn outdated_recreates_the_swapchain_and_warns_once_per_episode() {
        let mut recovery = SurfaceRecovery::default();

        assert!(recovery.on_outdated(), "the first frame warns");
        assert_eq!(recovery.take_pending(), Some(SurfaceReconfigure::Outdated));
        assert!(!recovery.on_outdated(), "repeats are not logged");
        assert_eq!(recovery.take_pending(), Some(SurfaceReconfigure::Outdated));

        assert!(recovery.on_success());
        assert!(recovery.on_outdated(), "a new episode warns again");
    }
}
