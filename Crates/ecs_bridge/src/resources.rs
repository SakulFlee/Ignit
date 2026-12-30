//! Engine state resources for ECS integration.
//!
//! Each type in this module represents a piece of engine state that can be
//! stored in the ECS world as a **resource**. The runtime writes into these
//! before running ECS schedules each frame, meaning every system sees a
//! consistent snapshot of frame-computed and event-driven state.
//!
//! All types implement `Component` via the blanket impl in `ignit_ecs`:
//! `impl<T: Any + Debug + Send + Sync> Component for T {}`

use std::collections::VecDeque;
use std::sync::Arc;

use cgmath::{Point2, Vector2};
use hashbrown::HashMap;
use ignit_core::logging::info;
use ignit_world_environment::CloudLayerParameters;

// ---------------------------------------------------------------------------
// Frame timing
// ---------------------------------------------------------------------------

/// Number of frames rendered since the application started.
///
/// Updated by the core schedule at the start of every redraw cycle.
/// Starts at 0 and monotonically increases.
#[derive(Debug, Clone, Copy)]
pub struct FrameCounter(pub u64);

/// Frame-rate statistics updated every second by the runtime.
///
/// Written by `ModuleRuntime::update()` alongside the optional `info!()` log
/// line controlled by [`PerformanceLogConfig`]. Read by HUD overlays (e.g. the
/// all-in-one template) to display live performance metrics on screen.
#[derive(Debug, Clone, Copy)]
pub struct FpsStats {
    /// Frames rendered in the last complete FPS window.
    pub fps: u64,
    /// Elapsed time covered by that window (seconds). This can exceed one
    /// second when a single frame or stall closes the window.
    pub total_delta_time: f64,
    /// Delta time of the most recent frame (seconds), clamped for gameplay.
    pub cycle_delta_time: f64,
}

impl Default for FpsStats {
    fn default() -> Self {
        Self {
            fps: 0,
            total_delta_time: 0.0,
            cycle_delta_time: 0.0,
        }
    }
}

/// Time elapsed since the previous frame, in seconds.
///
/// Measured as wall-clock time between consecutive `tick()` calls in the
/// event loop. **Includes** GPU present wait and event processing time
/// from the previous frame. Clamped to `[0.0, 1.0]` to prevent physics
/// explosions after stalls.
///
/// Written by the runtime just before the core schedule runs.
#[derive(Debug, Clone, Copy)]
pub struct DeltaTime(pub f64);

/// Total accumulated time since the application started, in seconds.
///
/// Updated each frame: `TotalTime += DeltaTime`. Unlike `DeltaTime` which
/// is overwritten each frame, this accumulates frame-over-frame.
#[derive(Debug, Clone, Copy)]
pub struct TotalTime(pub f64);

/// One stage of the render frame.
///
/// The runtime measures a fixed set of stages between surface acquisition and
/// present; each becomes one `TimingSample` in [`FrameTimings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingSample {
    /// Stable identifier for the stage, e.g. `"render"`.
    pub name: &'static str,
    /// The most recent frame's duration, in milliseconds.
    pub last_ms: f64,
    /// Mean duration over the accumulation window, in milliseconds.
    pub avg_ms: f64,
    /// Smallest duration seen in the current window, in milliseconds.
    pub min_ms: f64,
    /// Largest duration seen in the current window, in milliseconds.
    pub max_ms: f64,
}

/// Distribution of every stage over one timing window.
///
/// The CSV capture uses this to write mean, min, max and p95 columns instead
/// of only the per-window average.
#[derive(Debug, Clone, PartialEq)]
pub struct TimingWindow {
    /// Per-stage mean over the window, in milliseconds.
    pub averages: Vec<f64>,
    /// Per-stage minimum over the window, in milliseconds.
    pub min: Vec<f64>,
    /// Per-stage maximum over the window, in milliseconds.
    pub max: Vec<f64>,
    /// Per-stage 95th percentile over the window, in milliseconds.
    pub p95: Vec<f64>,
    /// Frames recorded in the window.
    pub frames: u64,
    /// Mean wall-clock frame delta over the window, in milliseconds.
    pub cdt_mean_ms: f64,
    /// Smallest wall-clock frame delta in the window, in milliseconds.
    pub cdt_min_ms: f64,
    /// Largest wall-clock frame delta in the window, in milliseconds.
    pub cdt_max_ms: f64,
    /// 95th percentile wall-clock frame delta in the window, in milliseconds.
    pub cdt_p95_ms: f64,
}

/// The stage identifiers the runtime measures, in the order they occur in a
/// frame. The GPU stages are derived from timestamp query results read back
/// from the renderer, and are only meaningful on backends that support
/// timestamp queries; elsewhere they stay at zero.
pub const TIMING_STAGES: [&str; 46] = [
    "surface_acq",
    "update",
    "ui_events",
    "input",
    "core schedule",
    "importer poll",
    "game_schedule",
    "engine events",
    "realize",
    "realize cameras",
    "realize lights",
    "realize models",
    "realize env",
    "stagger",
    "cull+extract",
    "bind+models",
    "volumetrics",
    "scene encode",
    "scene submit",
    "timestamp readback",
    "overlay main",
    "overlay layers",
    "present",
    "render_total",
    "frame limiter",
    "frame gap",
    "surface lock",
    "surface acquire",
    "surface view",
    "gpu complete",
    "gpu shadow",
    "gpu skybox",
    "gpu gbuffer",
    "gpu light culling",
    "gpu deferred",
    "gpu models",
    "gpu reflections",
    "gpu transparent",
    "gpu volumetric inject",
    "gpu volumetric accumulate",
    "gpu volumetric integrate",
    "gpu volumetric composite",
    "gpu scene total",
    "gpu volumetrics",
    "gpu tonemap",
    "gpu aa",
];

/// Stage indices, named so the runtime cannot silently drift from
/// [`TIMING_STAGES`].
/// Index of the surface acquisition stage.
pub const STAGE_SURFACE_ACQ: usize = 0;
/// Index of the per-frame update stage.
pub const STAGE_UPDATE: usize = 1;
/// Index of the UI event processing stage.
pub const STAGE_UI_EVENTS: usize = 2;
/// Index of the input snapshot stage.
pub const STAGE_INPUT: usize = 3;
/// Index of the core ECS schedule stage.
pub const STAGE_CORE_SCHEDULE: usize = 4;
/// Index of the importer polling stage.
pub const STAGE_IMPORTER_POLL: usize = 5;
/// Index of the game schedule stage.
pub const STAGE_GAME_SCHEDULE: usize = 6;
/// Index of the engine event processing stage.
pub const STAGE_ENGINE_EVENTS: usize = 7;
/// Index of the combined realization stage.
pub const STAGE_REALIZE: usize = 8;
/// Index of the camera realization stage.
pub const STAGE_REALIZE_CAMERAS: usize = 9;
/// Index of the light realization stage.
pub const STAGE_REALIZE_LIGHTS: usize = 10;
/// Index of the model realization stage.
pub const STAGE_REALIZE_MODELS: usize = 11;
/// Index of the environment realization stage.
pub const STAGE_REALIZE_ENV: usize = 12;
/// Index of the light/shadow stagger stage.
pub const STAGE_STAGGER: usize = 13;
/// Index of the culling and scene extraction stage.
pub const STAGE_CULL_EXTRACT: usize = 14;
/// Index of the bind-group and model buffer preparation stage.
pub const STAGE_BIND_MODELS: usize = 15;
/// Index of the volumetric pass stage.
pub const STAGE_VOLUMETRICS: usize = 16;
/// Index of the scene command encoding stage.
pub const STAGE_SCENE_ENCODE: usize = 17;
/// Index of the scene command submission stage.
pub const STAGE_SCENE_SUBMIT: usize = 18;
/// Index of the GPU timestamp readback stage.
pub const STAGE_TIMESTAMP_READBACK: usize = 19;
/// Index of the main overlay render stage.
pub const STAGE_OVERLAY_MAIN: usize = 20;
/// Index of the layer overlay render stage.
pub const STAGE_OVERLAY_LAYERS: usize = 21;
/// Index of the presentation stage.
pub const STAGE_PRESENT: usize = 22;
/// The renderer-only span from the end of update/surface acquisition to the
/// end of present. This is not the wall-clock frame period; see
/// [`RENDER_TOTAL_STAGE_INDEX`] and the `cdt_ms` timing window field.
pub const STAGE_RENDER_TOTAL: usize = 23;
/// Index of the frame limiter wait stage.
pub const STAGE_FRAME_LIMITER: usize = 24;
/// Index of the frame gap stage.
pub const STAGE_FRAME_GAP: usize = 25;
/// Index of the surface lock stage.
pub const STAGE_SURFACE_LOCK: usize = 26;
/// Index of the surface acquire stage.
pub const STAGE_SURFACE_ACQUIRE: usize = 27;
/// Index of the surface texture view stage.
pub const STAGE_SURFACE_VIEW: usize = 28;
/// Index of the GPU completion wait stage.
pub const STAGE_GPU_COMPLETE: usize = 29;
/// Index of the GPU shadow pass stage.
pub const STAGE_GPU_SHADOW: usize = 30;
/// Index of the GPU skybox pass stage.
pub const STAGE_GPU_SKYBOX: usize = 31;
/// Index of the GPU G-buffer pass stage.
pub const STAGE_GPU_GBUFFER: usize = 32;
/// Index of the GPU light culling stage.
pub const STAGE_GPU_LIGHT_CULLING: usize = 33;
/// Index of the GPU deferred lighting stage.
pub const STAGE_GPU_DEFERRED: usize = 34;
/// Index of the GPU model pass stage.
pub const STAGE_GPU_MODELS: usize = 35;
/// Index of the GPU reflection pass stage.
pub const STAGE_GPU_REFLECTIONS: usize = 36;
/// Index of the GPU transparent pass stage.
pub const STAGE_GPU_TRANSPARENT: usize = 37;
/// Index of the GPU volumetric injection stage.
pub const STAGE_GPU_VOLUMETRIC_INJECT: usize = 38;
/// Index of the GPU volumetric accumulation stage.
pub const STAGE_GPU_VOLUMETRIC_ACCUMULATE: usize = 39;
/// Index of the GPU volumetric integration stage.
pub const STAGE_GPU_VOLUMETRIC_INTEGRATE: usize = 40;
/// Index of the GPU volumetric composite stage.
pub const STAGE_GPU_VOLUMETRIC_COMPOSITE: usize = 41;
/// Index of the total GPU scene stage.
pub const STAGE_GPU_SCENE_TOTAL: usize = 42;
/// Index of the total GPU volumetrics stage.
pub const STAGE_GPU_VOLUMETRICS: usize = 43;
/// Index of the GPU tonemap stage.
pub const STAGE_GPU_TONEMAP: usize = 44;
/// Index of the GPU anti-aliasing stage.
pub const STAGE_GPU_AA: usize = 45;

/// The index of the `render_total` stage, which is the renderer-only duration
/// after surface acquisition and update. Add `update`, `surface_acq`,
/// `frame_limiter`, and `frame_gap` for the wall-clock frame period, or read
/// the `cdt_ms` timing-window field directly.
pub const RENDER_TOTAL_STAGE_INDEX: usize = STAGE_RENDER_TOTAL;

/// The first GPU stage. Stages at or after this index are invalid when the
/// backend does not support timestamp queries.
pub const GPU_STAGE_START: usize = STAGE_GPU_SHADOW;

/// Upper bound on a plausible duration for one timing stage, in milliseconds.
///
/// GPU timestamp results that exceed this, or that are negative or non-finite,
/// cannot describe real work: they come from a timestamp counter reset or from
/// pairing a begin and end timestamp recorded in different frames. Such values
/// are rejected instead of being recorded, so one bad sample cannot poison the
/// accumulated statistics or the graphs.
pub const MAX_GPU_STAGE_MS: f64 = 10_000.0;

/// Converts one GPU timestamp pair into a stage duration in milliseconds.
///
/// Returns `None` when the pair is not a plausible stage duration: the end
/// precedes the begin (a counter reset or a pair from different frames), the
/// result is not finite, or the span exceeds [`MAX_GPU_STAGE_MS`].
pub fn gpu_stage_ms(begin_ns: f64, end_ns: f64) -> Option<f64> {
    let ms = (end_ns - begin_ns) / 1_000_000.0;
    (ms.is_finite() && (0.0..=MAX_GPU_STAGE_MS).contains(&ms)).then_some(ms)
}

impl TimingSample {
    /// A zeroed sample for `index` into [`TIMING_STAGES`].
    ///
    /// # Panics
    /// If `index` is out of bounds.
    pub fn empty(index: usize) -> Self {
        Self {
            name: TIMING_STAGES[index],
            last_ms: 0.0,
            avg_ms: 0.0,
            min_ms: 0.0,
            max_ms: 0.0,
        }
    }
}

/// Controls whether [`FrameTimings`] retains graph history, and for how long.
///
/// The debug overlay updates this resource while its Performance window is
/// visible. When disabled, the next recorded frame clears the retained graph
/// history instead of growing it.
#[derive(Debug, Clone, Copy)]
pub struct TimingsHistoryConfig {
    /// Whether graph history should be retained.
    pub enabled: bool,
    /// How many seconds of history to keep.
    pub window_secs: f64,
}

/// Controls periodic performance logging.
///
/// When enabled, the runtime emits one FPS line and one timing/cache summary
/// per second. The debug UI exposes this as a toggle so the console can stay
/// quiet during normal play. Programmatic users can override the resource
/// after module setup, or insert it before the runtime starts.
#[derive(Debug, Clone, Copy, Default)]
pub struct PerformanceLogConfig {
    /// Whether to write FPS, timing and cache summaries to the log.
    pub console: bool,
    /// Whether to append one CSV row per timing window.
    pub csv: bool,
}

impl PerformanceLogConfig {
    /// The runtime's startup defaults: CSV capture is on in debug builds and
    /// off in release builds.
    ///
    /// `IGNIT_PERF_CSV=0` opts out in debug builds, while
    /// `IGNIT_PERF_CSV=1` opts a release build in. `IGNIT_PERF_CONSOLE`
    /// controls the corresponding console summaries independently.
    pub fn for_current_build() -> Self {
        Self {
            console: env_flag("IGNIT_PERF_CONSOLE").unwrap_or(false),
            csv: env_flag("IGNIT_PERF_CSV").unwrap_or(cfg!(debug_assertions)),
        }
    }
}

/// Parses an environment switch, treating common false spellings as disabled.
fn env_flag(name: &str) -> Option<bool> {
    let value = std::env::var_os(name)?;
    Some(parse_env_flag(&value.to_string_lossy()))
}

fn parse_env_flag(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "false" | "no" | "off"
    )
}

impl Default for TimingsHistoryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            window_secs: 10.0,
        }
    }
}

/// Health of the asynchronous GPU timestamp readback.
///
/// The renderer only advances its timestamp generation when a new readback
/// completes. Track how many consecutive frames have seen the same generation
/// so the debug UI can distinguish unavailable timestamps from a sample that
/// has gone stale because the GPU is behind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuTimestampHealth {
    supported: bool,
    last_generation: Option<u64>,
    stale_frames: u32,
}

impl GpuTimestampHealth {
    /// Records the timestamp support and generation for one frame.
    pub fn update(&mut self, supported: bool, generation: u64) {
        self.supported = supported;

        if !supported {
            self.last_generation = None;
            self.stale_frames = 0;
            return;
        }

        if self.last_generation == Some(generation) {
            self.stale_frames = self.stale_frames.saturating_add(1);
        } else {
            self.stale_frames = 0;
        }
        self.last_generation = Some(generation);
    }

    /// Whether the backend supports timestamp queries.
    pub fn supported(&self) -> bool {
        self.supported
    }

    /// Number of consecutive frames without a new timestamp generation.
    pub fn stale_frames(&self) -> u32 {
        self.stale_frames
    }

    /// Whether timestamps are supported but the latest sample is stale.
    pub fn is_stale(&self) -> bool {
        self.supported && self.stale_frames > 0
    }
}

/// Per-stage frame timings plus a rolling history, for debug overlays.
///
/// The runtime writes this resource at the end of every redraw, right after
/// present. Unlike the `info!` timing line it replaces, the statistics are
/// *not* reset on print: `avg_ms`/`min_ms`/`max_ms` keep accumulating until
/// [`Self::clear`] is called, and a bounded history is retained so a graph can
/// plot recent frames.
#[derive(Debug, Clone)]
pub struct FrameTimings {
    samples: Vec<TimingSample>,
    /// Running totals backing `avg_ms`, reset by [`Self::clear`].
    totals: Vec<f64>,
    count: u64,
    /// Renderer-only total per frame, oldest first.
    ///
    /// This is the `render_total` stage, not the wall-clock frame period. Use
    /// `cdt_history` (or the frame-gap/update/surface stages) for the full
    /// period.
    render_ms: VecDeque<f32>,
    /// Per-stage durations over time, oldest first. One entry per frame, each
    /// holding one value per stage in [`TIMING_STAGES`] order.
    history: VecDeque<Vec<f64>>,
    /// Time of each retained graph frame, oldest first. Parallel to `history`
    /// and `render_ms`.
    history_times: VecDeque<f64>,
    /// Wall-clock frame delta per retained graph frame, in milliseconds.
    cdt_history: VecDeque<f32>,
    /// Totals for the current one-second log window only. Independent of
    /// `totals`, so emitting the summary never disturbs the overlay.
    window_totals: Vec<f64>,
    /// Per-stage samples for the current window, used for percentiles.
    window_values: Vec<Vec<f64>>,
    window_min: Vec<f64>,
    window_max: Vec<f64>,
    window_cdt_total: f64,
    window_cdt_values: Vec<f64>,
    window_count: u64,
    last_print: std::time::Instant,
    gpu_timestamp_health: GpuTimestampHealth,
}

impl FrameTimings {
    /// Hard cap on retained graph frames.
    ///
    /// The selected time window normally evicts much earlier; this bounds
    /// memory if the renderer runs at an extreme frame rate.
    pub const HISTORY_LEN: usize = 16_384;

    /// How often the `info!` timing summary is emitted, in seconds.
    const LOG_INTERVAL_SECS: f64 = 1.0;

    /// A fresh, empty set of timings.
    pub fn new() -> Self {
        let stages = TIMING_STAGES.len();

        Self {
            samples: (0..stages).map(TimingSample::empty).collect(),
            totals: vec![0.0; stages],
            count: 0,
            render_ms: VecDeque::with_capacity(256),
            history: VecDeque::with_capacity(256),
            history_times: VecDeque::with_capacity(256),
            cdt_history: VecDeque::with_capacity(256),
            window_totals: vec![0.0; stages],
            window_values: (0..stages).map(|_| Vec::with_capacity(256)).collect(),
            window_min: vec![0.0; stages],
            window_max: vec![0.0; stages],
            window_cdt_total: 0.0,
            window_cdt_values: Vec::with_capacity(256),
            window_count: 0,
            last_print: std::time::Instant::now(),
            gpu_timestamp_health: GpuTimestampHealth::default(),
        }
    }

    /// Health of the asynchronous GPU timestamp readback.
    pub fn gpu_timestamp_health(&self) -> GpuTimestampHealth {
        self.gpu_timestamp_health
    }

    /// Updates the GPU timestamp health from the renderer's latest generation.
    pub fn update_gpu_timestamp_health(&mut self, supported: bool, generation: u64) {
        self.gpu_timestamp_health.update(supported, generation);
    }

    /// The per-stage samples, in frame order.
    pub fn samples(&self) -> &[TimingSample] {
        &self.samples
    }

    /// The number of frames accumulated since the last [`Self::clear`].
    pub fn frame_count(&self) -> u64 {
        self.count
    }

    /// Renderer-only total per frame, oldest first.
    pub fn render_ms(&self) -> &VecDeque<f32> {
        &self.render_ms
    }

    /// Per-stage durations over time, oldest first.
    pub fn history(&self) -> &VecDeque<Vec<f64>> {
        &self.history
    }

    /// Timestamps of the retained graph frames, oldest first.
    pub fn history_times(&self) -> &VecDeque<f64> {
        &self.history_times
    }

    /// Wall-clock frame delta per retained graph frame, in milliseconds.
    pub fn cdt_history(&self) -> &VecDeque<f32> {
        &self.cdt_history
    }

    /// The first index of the retained frames that fall within the last
    /// `seconds` seconds.
    pub fn window_start(&self, seconds: f64) -> usize {
        let Some(latest) = self.history_times.back().copied() else {
            return 0;
        };

        if !seconds.is_finite() {
            return 0;
        }

        let cutoff = latest - seconds.max(0.0);

        self.history_times
            .iter()
            .position(|time| *time >= cutoff)
            .unwrap_or(self.history_times.len())
    }

    /// Records one frame's worth of stage durations, in [`TIMING_STAGES`]
    /// order.
    ///
    /// This keeps graph history enabled indefinitely and is primarily useful
    /// for tests and simple callers. The runtime uses
    /// [`Self::record_at`] with a [`TimingsHistoryConfig`].
    ///
    /// `durations` must have exactly [`TIMING_STAGES`] entries; anything else
    /// is ignored, so a mismatch in the runtime can't corrupt the history.
    pub fn record(&mut self, durations: &[f64]) {
        let elapsed = self.count as f64 / 60.0;

        self.record_at(
            durations,
            elapsed,
            0.0,
            TimingsHistoryConfig {
                enabled: true,
                window_secs: f64::INFINITY,
            },
        );
    }

    /// Records one frame's stage durations and graph metrics.
    ///
    /// The cumulative statistics always update. Graph history only grows while
    /// `config.enabled` is set; otherwise any retained graph history is
    /// cleared. When enabled, frames older than `config.window_secs` are
    /// evicted.
    pub fn record_at(
        &mut self,
        durations: &[f64],
        elapsed: f64,
        cdt_ms: f64,
        config: TimingsHistoryConfig,
    ) {
        if durations.len() != self.samples.len() {
            return;
        }

        let first_window_sample = self.window_count == 0;
        self.count += 1;
        self.window_count += 1;
        self.window_cdt_total += cdt_ms;
        self.window_cdt_values.push(cdt_ms);

        // Seed cumulative min/max from the first sample, and window min/max
        // from the first sample of each window. Starting them at 0.0 would
        // pin `min_ms` at 0 forever, since durations are never negative.
        let first_overall = self.count == 1;

        for (index, &duration) in durations.iter().enumerate() {
            // A non-finite or negative sample (a rejected GPU timestamp pair
            // that slipped through) must not poison the running totals.
            let duration = duration.max(0.0);
            self.totals[index] += duration;
            self.window_totals[index] += duration;
            self.window_values[index].push(duration);

            if first_window_sample {
                self.window_min[index] = duration;
                self.window_max[index] = duration;
            } else {
                self.window_min[index] = self.window_min[index].min(duration);
                self.window_max[index] = self.window_max[index].max(duration);
            }

            let sample = &mut self.samples[index];
            sample.last_ms = duration;

            if first_overall {
                sample.min_ms = duration;
                sample.max_ms = duration;
            } else {
                sample.min_ms = sample.min_ms.min(duration);
                sample.max_ms = sample.max_ms.max(duration);
            }
        }

        let n = self.count as f64;
        for (index, sample) in self.samples.iter_mut().enumerate() {
            sample.avg_ms = self.totals[index] / n;
        }

        if !config.enabled {
            if !self.history.is_empty() {
                self.history.clear();
                self.render_ms.clear();
                self.history_times.clear();
                self.cdt_history.clear();
            }

            return;
        }

        self.history_times.push_back(elapsed);
        self.render_ms
            .push_back(durations[RENDER_TOTAL_STAGE_INDEX] as f32);
        self.cdt_history.push_back(cdt_ms as f32);
        self.history.push_back(durations.to_vec());

        while self.history.len() > Self::HISTORY_LEN {
            self.history.pop_front();
            self.render_ms.pop_front();
            self.history_times.pop_front();
            self.cdt_history.pop_front();
        }

        if config.window_secs.is_finite() {
            let cutoff = elapsed - config.window_secs.max(0.0);

            while self
                .history_times
                .front()
                .is_some_and(|time| *time < cutoff)
            {
                self.history.pop_front();
                self.render_ms.pop_front();
                self.history_times.pop_front();
                self.cdt_history.pop_front();
            }
        }
    }

    /// Resets the accumulating statistics, keeping the history and `last_ms`.
    ///
    /// `avg_ms`/`min_ms`/`max_ms` are re-derived from the first frame recorded
    /// after this call, so they read as zero in the meantime.
    pub fn clear(&mut self) {
        self.totals.iter_mut().for_each(|total| *total = 0.0);
        self.count = 0;
        self.samples.iter_mut().for_each(|sample| {
            sample.avg_ms = 0.0;
            sample.min_ms = 0.0;
            sample.max_ms = 0.0;
        });
        self.gpu_timestamp_health = GpuTimestampHealth::default();
    }

    /// Emits the `info!` timing summary at most once per second, returning the
    /// per-stage averages over that window.
    ///
    /// The accumulating statistics are untouched, so the summary and a debug
    /// overlay reading [`Self::samples`] never interfere.
    pub fn try_log(&mut self) -> Option<Vec<f64>> {
        self.try_log_if(true)
    }

    /// Like [`Self::try_log`], but only emits the summary when `enabled` is
    /// set.
    ///
    /// The one-second window is reset either way, so enabling logging starts
    /// with a fresh sample rather than a backlog accumulated while it was off.
    /// The return value is `Some` only when a line was emitted.
    pub fn try_log_if(&mut self, enabled: bool) -> Option<Vec<f64>> {
        self.try_log_window(enabled)
            .and_then(|averages| enabled.then_some(averages))
    }

    /// Takes the current one-second window, optionally emitting the console
    /// summary.
    ///
    /// The returned value contains per-stage mean/min/max/p95 plus wall-clock
    /// frame-delta statistics. Unlike [`Self::try_log_if`], it returns the
    /// window even when the console line is suppressed.
    pub fn take_window(&mut self, console: bool) -> Option<TimingWindow> {
        if self.window_count == 0
            || self.last_print.elapsed().as_secs_f64() < Self::LOG_INTERVAL_SECS
        {
            return None;
        }

        let n = self.window_count as f64;
        let averages = self
            .window_totals
            .iter()
            .map(|total| total / n)
            .collect::<Vec<_>>();
        let min = self.window_min.clone();
        let max = self.window_max.clone();
        let p95 = self
            .window_values
            .iter()
            .map(|values| percentile(values, 0.95))
            .collect::<Vec<_>>();

        let mut cdt_values = self.window_cdt_values.clone();
        cdt_values.sort_by(|a, b| a.total_cmp(b));
        let cdt_mean_ms = self.window_cdt_total / n;
        let cdt_min_ms = cdt_values.first().copied().unwrap_or(0.0);
        let cdt_max_ms = cdt_values.last().copied().unwrap_or(0.0);
        let cdt_p95_ms = percentile_sorted(&cdt_values, 0.95);

        let window = TimingWindow {
            averages: averages.clone(),
            min,
            max,
            p95,
            frames: self.window_count,
            cdt_mean_ms,
            cdt_min_ms,
            cdt_max_ms,
            cdt_p95_ms,
        };

        if console {
            let mut line = format!("TIMING avg({} frames):", self.window_count);
            for (index, name) in TIMING_STAGES.iter().enumerate() {
                if index == GPU_STAGE_START {
                    line.push_str(" |");
                }
                line.push_str(&format!(" {name}={:.2}ms", averages[index]));
            }
            info!("{line}");
        }

        self.window_totals.iter_mut().for_each(|total| *total = 0.0);
        self.window_values
            .iter_mut()
            .for_each(|values| values.clear());
        self.window_cdt_total = 0.0;
        self.window_cdt_values.clear();
        self.window_count = 0;
        self.last_print = std::time::Instant::now();

        Some(window)
    }

    /// Takes the current window and returns only the per-stage means.
    ///
    /// Kept for callers that do not need the distribution columns.
    pub fn try_log_window(&mut self, console: bool) -> Option<Vec<f64>> {
        self.take_window(console).map(|window| window.averages)
    }
}

/// 95th percentile of `values`, ignoring sort order.
fn percentile(values: &[f64], q: f64) -> f64 {
    let mut values = values.to_vec();
    values.sort_by(|a, b| a.total_cmp(b));
    percentile_sorted(&values, q)
}

fn percentile_sorted(values: &[f64], q: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }

    let index = ((values.len() - 1) as f64 * q.clamp(0.0, 1.0)).round() as usize;
    values[index]
}

impl Default for FrameTimings {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Input & window
// ---------------------------------------------------------------------------

/// Current mouse cursor position in window coordinates, as reported by the
/// most recent `CursorMoved` event.
///
/// Written from the winit event handler (at event time), potentially
/// multiple times between redraws. Systems that read this see the *latest*
/// position at the start of the frame.
#[derive(Debug, Clone, Copy)]
pub struct CursorPosition(pub Vector2<f64>);

/// Current window dimensions in logical pixels.
///
/// Written from the `Resized` winit event handler. Updated asynchronously
/// relative to the frame loop.
#[derive(Debug, Clone, Copy)]
pub struct WindowSize(pub Vector2<u32>);

/// The latest cursor position converted into world-2D space.
///
/// Written once per frame by the 2D scene's cursor system, using
/// [`CursorPosition`], [`WindowSize`], and the active 2D camera. Physics
/// queries and gameplay systems read this instead of converting screen
/// coordinates themselves, so zoom and resize handling stay in one place.
///
/// `None` until a 2D camera exists and a cursor position has been reported.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CursorWorld2D(pub Option<Point2<f32>>);

/// Rect of the window surface reserved for the 3D scene.
///
/// Written by the UI layer when docked panels reserve space, and read by the
/// runtime before camera realization and rendering. Coordinates are physical
/// surface pixels relative to the top-left of the surface. When `valid` is
/// false, or the rect covers the whole window, renderers take the fast path and
/// draw the scene into the full surface.
///
/// ```
/// use ignit_ecs_bridge::SceneViewport;
///
/// let viewport = SceneViewport::full(1920.0, 1080.0, [0.0, 0.0, 0.0, 1.0]);
/// assert!(viewport.is_full(1920.0, 1080.0));
/// assert!((viewport.aspect().unwrap() - 16.0 / 9.0).abs() < 1e-6);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneViewport {
    /// Left edge of the viewport in physical surface pixels.
    pub x: f32,
    /// Top edge of the viewport in physical surface pixels.
    pub y: f32,
    /// Viewport width in physical surface pixels.
    pub width: f32,
    /// Viewport height in physical surface pixels.
    pub height: f32,
    /// Whether the viewport rect has been published and is usable.
    pub valid: bool,
    /// Whether the 3D scene should be drawn at all. `false` keeps the surface
    /// cleared to [`Self::background`] while UI and overlays still render.
    pub visible: bool,
    /// Linear RGBA colour used for the surface outside the viewport.
    pub background: [f32; 4],
}

impl Default for SceneViewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            valid: false,
            visible: true,
            background: [0.045, 0.052, 0.075, 1.0],
        }
    }
}

impl SceneViewport {
    /// A visible viewport covering the full surface at the given size.
    pub fn full(width: f32, height: f32, background: [f32; 4]) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width,
            height,
            valid: true,
            visible: true,
            background,
        }
    }

    /// A viewport whose scene is hidden but whose background still clears.
    pub fn hidden(background: [f32; 4]) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            valid: false,
            visible: false,
            background,
        }
    }

    /// Whether this valid viewport covers almost the entire surface.
    pub fn is_full(&self, width: f32, height: f32) -> bool {
        self.valid
            && self.x.abs() <= 0.5
            && self.y.abs() <= 0.5
            && (self.width - width).abs() <= 0.5
            && (self.height - height).abs() <= 0.5
    }

    /// Aspect ratio of the viewport, if it is valid and has non-zero height.
    pub fn aspect(&self) -> Option<f32> {
        (self.valid && self.height > 0.0).then_some(self.width / self.height)
    }
}

/// How the scene reaches the surface.
///
/// ```
/// use ignit_ecs_bridge::{ScenePresentation, ScenePresentationMode};
///
/// let mode = ScenePresentationMode(ScenePresentation::Texture);
/// assert!(mode.is_texture());
/// assert!(!ScenePresentationMode::default().is_texture());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScenePresentation {
    /// The scene renders directly into the swapchain surface.
    #[default]
    Surface,
    /// The scene renders into an offscreen texture that the UI samples.
    Texture,
}

/// Requests either direct or offscreen scene presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScenePresentationMode(pub ScenePresentation);

impl ScenePresentationMode {
    /// Whether the scene renders to an offscreen texture instead of the surface.
    pub fn is_texture(&self) -> bool {
        self.0 == ScenePresentation::Texture
    }
}

/// Offscreen scene colour target published for the UI layer.
///
/// The runtime fills this while the viewport is floating. `source` is the
/// physical rectangle the scene was rendered into; the UI samples it as a
/// sub-rectangle of `view`.
#[derive(Clone, Debug, Default)]
pub struct SceneTargetSurface {
    /// Texture view of the offscreen scene color target, if allocated.
    pub view: Option<wgpu::TextureView>,
    /// Width of the offscreen target in physical pixels.
    pub width: u32,
    /// Height of the offscreen target in physical pixels.
    pub height: u32,
    /// Physical `[x, y, width, height]` scene rectangle.
    pub source: [f32; 4],
    /// Bumped whenever `view` changes so the UI can re-register its bind group.
    pub revision: u64,
}

/// Render-stage atlas published for the debug UI's pipeline overview.
///
/// The renderer owns the texture; the runtime republishes this resource when
/// the renderer is recreated. The UI samples individual tiles through their UV
/// rectangles rather than registering one texture per stage.
#[derive(Clone, Debug, Default)]
pub struct DebugViewAtlas {
    /// Texture view of the render-stage atlas, if allocated.
    pub view: Option<wgpu::TextureView>,
    /// Bumped whenever `view` changes so the UI can re-register its bind group.
    pub revision: u64,
}

/// Controls whether the mouse cursor is grabbed and hidden on startup.
///
/// Set this resource during `Module::setup()` to have the engine
/// automatically grab the cursor — no need to push `CursorGrabbed` events.
#[derive(Debug, Clone, Copy)]
pub struct CursorGrabConfig(pub bool);

/// Live cursor grab state — updated by the engine's cursor toggle system
/// and read by the camera controller to skip mouse rotation when the cursor is free.
#[derive(Debug, Clone, Copy)]
pub struct CursorGrabState(pub bool);

/// A snapshot of the engine's aggregated input state at the start of the
/// current frame.
///
/// Cloned from `AppRuntime::input_state` just before schedules run, so
/// systems see a deterministic input state for the entire frame even if
/// more input events arrive during system execution.
#[derive(Debug, Clone)]
pub struct InputSnapshot(pub ignit_input::InputState);

// ---------------------------------------------------------------------------
// GPU device / queue wrappers
// ---------------------------------------------------------------------------

/// Shared reference to the wgpu [`Device`](wgpu::Device).
///
/// Wrapped in `Arc` because `Device` implements neither `Clone` nor `Copy`,
/// but systems only need shared access for resource creation / queries
/// (all `Device` methods take `&self`).
///
/// ```no_run
/// use ignit_ecs_bridge::DeviceResource;
/// use std::sync::Arc;
///
/// # fn insert_device(device: Arc<wgpu::Device>) {
/// let mut world = ignit_ecs::World::new();
/// world.insert_resource(DeviceResource(device));
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct DeviceResource(pub Arc<wgpu::Device>);

/// Shared reference to the wgpu [`Queue`](wgpu::Queue).
///
/// Wrapped in `Arc` — `Queue::write_buffer` and friends take `&self`,
/// so shared access suffices for most use cases.
#[derive(Debug, Clone)]
pub struct QueueResource(pub Arc<wgpu::Queue>);

/// Shared reference to the wgpu [`Adapter`](wgpu::Adapter).
///
/// Kept for tooling that needs the selected adapter after startup.
#[derive(Debug, Clone)]
pub struct AdapterResource(pub Arc<wgpu::Adapter>);

/// Generic window event forwarded to the engine UI phases.
///
/// This is the event queue consumed by the engine UI update phase.
/// Each event is converted to the generic UI input model.
#[derive(Debug, Clone)]
pub enum WindowEvent {
    /// The cursor moved to a new window position.
    CursorMoved {
        /// New cursor position in physical window coordinates.
        position: winit::dpi::PhysicalPosition<f64>,
    },
    /// A mouse button changed state.
    MouseInput {
        /// Whether the button was pressed or released.
        state: winit::event::ElementState,
        /// Which mouse button changed.
        button: winit::event::MouseButton,
    },
    /// The mouse wheel scrolled.
    MouseWheel {
        /// Scroll distance for this event.
        delta: winit::event::MouseScrollDelta,
    },
    /// A keyboard key changed state.
    KeyboardInput {
        /// Windowing key event payload.
        event: winit::event::KeyEvent,
        /// Whether the event was synthesized rather than from a real device.
        is_synthetic: bool,
    },
    /// The active modifier keys changed.
    ModifiersChanged(winit::keyboard::ModifiersState),
    /// The window was resized.
    Resized(winit::dpi::PhysicalSize<u32>),
    /// The window scale factor changed.
    ScaleFactorChanged(f64),
    /// The window gained or lost focus.
    Focused(bool),
    /// A touch input event occurred.
    Touch(winit::event::Touch),
    /// An input-method composition event occurred.
    Ime(winit::event::Ime),
}

/// Queue of generic window events consumed by the UI phase.
pub struct WindowEventQueue {
    /// Queued events waiting to be drained by the UI phase.
    pub events: Vec<WindowEvent>,
    /// Latest known cursor position in physical window coordinates.
    pub cursor_position: Option<winit::dpi::PhysicalPosition<f64>>,
    /// Latest active keyboard modifier state.
    pub modifiers: winit::keyboard::ModifiersState,
    /// Latest window scale factor.
    pub scale_factor: f64,
    /// Latest window size in physical pixels.
    pub size: winit::dpi::PhysicalSize<u32>,
}

impl Default for WindowEventQueue {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            cursor_position: None,
            modifiers: winit::keyboard::ModifiersState::empty(),
            scale_factor: 1.0,
            size: winit::dpi::PhysicalSize::new(0, 0),
        }
    }
}

impl WindowEventQueue {
    /// Records an event and updates the cached cursor, modifier, or size state.
    pub fn push(&mut self, event: WindowEvent) {
        match &event {
            WindowEvent::CursorMoved { position } => {
                self.cursor_position = Some(*position);
            }
            WindowEvent::Touch(touch) => {
                self.cursor_position = Some(touch.location);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = *modifiers;
            }
            WindowEvent::Resized(size) => {
                self.size = *size;
            }
            WindowEvent::ScaleFactorChanged(scale) => {
                self.scale_factor = *scale;
            }
            _ => {}
        }
        self.events.push(event);
    }

    /// Removes and returns all queued events.
    pub fn drain(&mut self) -> Vec<WindowEvent> {
        std::mem::take(&mut self.events)
    }
}

/// Window scale factor exposed to UI systems and input capture.
#[derive(Debug, Clone, Copy)]
pub struct WindowScaleFactor(pub f64);

impl Default for WindowScaleFactor {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Cursor icon requested by the engine UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorIcon {
    /// The platform default arrow cursor.
    #[default]
    Default,
    /// A pointing hand cursor.
    Pointer,
    /// An I-beam text-selection cursor.
    Text,
    /// A horizontal resize cursor.
    ResizeHorizontal,
    /// A vertical resize cursor.
    ResizeVertical,
    /// Resize the top edge of a floating window.
    ResizeNorth,
    /// Resize the bottom edge of a floating window.
    ResizeSouth,
    /// Resize the right edge of a floating window.
    ResizeEast,
    /// Resize the left edge of a floating window.
    ResizeWest,
    /// Resize the top-left or bottom-right corner of a floating window.
    ResizeNwSe,
    /// Resize the top-right or bottom-left corner of a floating window.
    ResizeNeSw,
    /// An open-hand cursor indicating draggable content.
    Grab,
    /// A closed-hand cursor used while dragging.
    Grabbing,
}

impl CursorIcon {
    /// Converts the engine cursor to the windowing cursor.
    pub fn to_winit(self) -> winit::window::CursorIcon {
        match self {
            Self::Default => winit::window::CursorIcon::Default,
            Self::Pointer => winit::window::CursorIcon::Pointer,
            Self::Text => winit::window::CursorIcon::Text,
            Self::ResizeHorizontal => winit::window::CursorIcon::ColResize,
            Self::ResizeVertical => winit::window::CursorIcon::RowResize,
            Self::ResizeNorth => winit::window::CursorIcon::NResize,
            Self::ResizeSouth => winit::window::CursorIcon::SResize,
            Self::ResizeEast => winit::window::CursorIcon::EResize,
            Self::ResizeWest => winit::window::CursorIcon::WResize,
            Self::ResizeNwSe => winit::window::CursorIcon::NwseResize,
            Self::ResizeNeSw => winit::window::CursorIcon::NeswResize,
            Self::Grab => winit::window::CursorIcon::Grab,
            Self::Grabbing => winit::window::CursorIcon::Grabbing,
        }
    }
}

/// Snapshot of gamepad controls for UI navigation.
///
/// Captured before the game snapshot is masked so the quick menu can still
/// navigate while gameplay input is captured.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UiGamepadInput {
    /// Left shoulder/bumper (`L1`).
    pub left_bumper: bool,
    /// Right shoulder/bumper (`R1`).
    pub right_bumper: bool,
    /// Up direction on the D-pad.
    pub dpad_up: bool,
    /// Down direction on the D-pad.
    pub dpad_down: bool,
    /// Left direction on the D-pad.
    pub dpad_left: bool,
    /// Right direction on the D-pad.
    pub dpad_right: bool,
    /// South face button (`A` / Cross).
    pub south: bool,
    /// East face button (`B` / Circle).
    pub east: bool,
    /// North face button (`Y` / Triangle).
    pub north: bool,
    /// West face button (`X` / Square).
    pub west: bool,
    /// Start/menu button.
    pub start: bool,
    /// Left stick in UI coordinates: `[x_right, y_up]`.
    pub left_stick: [f32; 2],
}

/// Current keyboard modifiers, mirrored for systems that need shortcuts.
///
/// Plain debug panel keys ignore held modifiers; the quick settings menu uses
/// the physical Backquote key and its own capture state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputModifiers(pub winit::keyboard::ModifiersState);

impl InputModifiers {
    /// Whether the active modifiers are exactly `expected`.
    ///
    /// Custom shortcuts use this to avoid firing when another modifier is
    /// also held.
    pub fn matches_exactly(self, expected: winit::keyboard::ModifiersState) -> bool {
        use winit::keyboard::ModifiersState;
        self.0.contains(expected)
            && [
                ModifiersState::SHIFT,
                ModifiersState::CONTROL,
                ModifiersState::ALT,
                ModifiersState::SUPER,
            ]
            .into_iter()
            .all(|modifier| expected.contains(modifier) || !self.0.contains(modifier))
    }
}

/// Generic UI input capture for the current frame.
///
/// `pointer`/`wheel`/`keyboard`/`text` mask the corresponding game input.
/// `captured_touches` and `mouse_drag` describe pointer ownership while
/// the engine UI is processing input.
#[derive(Debug, Clone, Default)]
pub struct InputCapture {
    /// Whether UI owns pointer input this frame.
    pub pointer: bool,
    /// Whether UI owns mouse wheel input this frame.
    pub wheel: bool,
    /// Whether UI owns keyboard input this frame.
    pub keyboard: bool,
    /// Whether UI owns text input this frame.
    pub text: bool,
    /// Whether UI owns gamepad input this frame.
    pub gamepad: bool,
    /// A modal overlay suppresses all gameplay input while open.
    pub modal: bool,
    /// Cursor icon requested by the UI for this frame.
    pub cursor: Option<CursorIcon>,
    /// Touch identifiers currently captured by the UI.
    pub captured_touches: hashbrown::HashSet<u64>,
    /// Whether a UI mouse drag is in progress.
    pub mouse_drag: bool,
}

impl InputCapture {
    /// Resets every capture flag, cursor request, and touch capture.
    pub fn clear(&mut self) {
        self.pointer = false;
        self.wheel = false;
        self.keyboard = false;
        self.text = false;
        self.gamepad = false;
        self.modal = false;
        self.cursor = None;
        self.captured_touches.clear();
        self.mouse_drag = false;
    }

    /// Returns whether the touch identified by `id` is captured by the UI.
    pub fn captures_touch(&self, id: u64) -> bool {
        self.captured_touches.contains(&id)
    }
}

// ---------------------------------------------------------------------------
// Engine events (replace AppEvent)
// ---------------------------------------------------------------------------

/// Engine-level events that systems can emit and the runtime processes.
///
/// Systems push events into the `EngineEvents` resource during their execution.
/// After all schedules run, the runtime drains and processes them.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// Grab or release the mouse cursor.
    CursorGrabbed(bool),
    /// Show or hide the mouse cursor.
    CursorVisible(bool),
    /// Request application closure (graceful exit).
    RequestClose,
    /// Force application closure with an exit code.
    ForceClose {
        /// Process exit code to return after closing.
        exit_code: i32,
    },
    /// Request a window redraw.
    RequestRedraw,
}

/// Collection of engine events emitted by systems during the current frame.
///
/// Inserted as an ECS resource. Systems push events via `ResMut<EngineEvents>`.
/// The runtime drains this after schedules finish and processes each event.
///
/// ```
/// use ignit_ecs_bridge::{EngineEvent, EngineEvents};
///
/// let mut events = EngineEvents::default();
/// events.push(EngineEvent::RequestClose);
/// let drained = events.drain();
/// assert_eq!(drained.len(), 1);
/// assert!(events.is_empty());
/// ```
#[derive(Debug, Clone, Default)]
pub struct EngineEvents(pub Vec<EngineEvent>);

impl EngineEvents {
    /// Queues an engine event for the runtime to process after schedules run.
    pub fn push(&mut self, event: EngineEvent) {
        self.0.push(event);
    }

    /// Removes and returns all queued engine events.
    pub fn drain(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.0)
    }

    /// Returns whether no engine events are queued.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[test]
    fn input_capture_clear_resets_gamepad_and_modal_flags() {
        let mut capture = InputCapture {
            pointer: true,
            wheel: true,
            keyboard: true,
            text: true,
            gamepad: true,
            modal: true,
            ..Default::default()
        };
        capture.clear();
        assert!(!capture.pointer);
        assert!(!capture.wheel);
        assert!(!capture.keyboard);
        assert!(!capture.text);
        assert!(!capture.gamepad);
        assert!(!capture.modal);
    }

    fn cursor_icons_map_to_winit() {
        for (engine, window) in [
            (CursorIcon::Default, winit::window::CursorIcon::Default),
            (CursorIcon::Pointer, winit::window::CursorIcon::Pointer),
            (CursorIcon::Text, winit::window::CursorIcon::Text),
            (
                CursorIcon::ResizeHorizontal,
                winit::window::CursorIcon::ColResize,
            ),
            (
                CursorIcon::ResizeVertical,
                winit::window::CursorIcon::RowResize,
            ),
            (CursorIcon::ResizeNorth, winit::window::CursorIcon::NResize),
            (CursorIcon::ResizeSouth, winit::window::CursorIcon::SResize),
            (CursorIcon::ResizeEast, winit::window::CursorIcon::EResize),
            (CursorIcon::ResizeWest, winit::window::CursorIcon::WResize),
            (
                CursorIcon::ResizeNwSe,
                winit::window::CursorIcon::NwseResize,
            ),
            (
                CursorIcon::ResizeNeSw,
                winit::window::CursorIcon::NeswResize,
            ),
            (CursorIcon::Grab, winit::window::CursorIcon::Grab),
            (CursorIcon::Grabbing, winit::window::CursorIcon::Grabbing),
        ] {
            assert_eq!(engine.to_winit(), window);
        }
    }

    /// A frame whose CPU stages each took `cpu_total`, with no GPU timestamps.
    fn frame(cpu_total: f64) -> Vec<f64> {
        let mut durations = vec![cpu_total; STAGE_RENDER_TOTAL];
        durations.resize(TIMING_STAGES.len(), 0.0);
        durations[RENDER_TOTAL_STAGE_INDEX] = cpu_total;
        durations
    }

    #[test]
    fn frame_timings_starts_with_healthy_gpu_timestamps() {
        let timings = FrameTimings::new();
        let health = timings.gpu_timestamp_health();

        assert!(!health.supported());
        assert!(!health.is_stale());
        assert_eq!(health.stale_frames(), 0);
    }

    #[test]
    fn gpu_timestamp_health_counts_repeated_generations() {
        let mut health = GpuTimestampHealth::default();

        health.update(true, 0);
        assert!(health.supported());
        assert!(!health.is_stale(), "the first sample cannot be stale");

        health.update(true, 0);
        assert!(health.is_stale());
        assert_eq!(health.stale_frames(), 1);

        health.update(true, 0);
        assert_eq!(health.stale_frames(), 2);

        health.update(true, 7);
        assert!(!health.is_stale(), "a new generation refreshes the sample");
        assert_eq!(health.stale_frames(), 0);

        health.update(false, 7);
        assert!(!health.supported());
        assert!(!health.is_stale());
        assert_eq!(health.stale_frames(), 0);
    }

    #[test]
    fn frame_timings_starts_zeroed_with_named_stages() {
        let timings = FrameTimings::new();

        assert_eq!(timings.samples().len(), TIMING_STAGES.len());
        assert_eq!(timings.frame_count(), 0);
        assert!(timings.render_ms().is_empty());
        assert!(timings.history().is_empty());

        for (index, sample) in timings.samples().iter().enumerate() {
            assert_eq!(sample.name, TIMING_STAGES[index]);
            assert_eq!(sample.last_ms, 0.0);
            assert_eq!(sample.avg_ms, 0.0);
        }
    }

    #[test]
    fn frame_timings_tracks_last_avg_min_max() {
        let mut timings = FrameTimings::new();

        for value in [2.0, 4.0, 6.0] {
            timings.record(&frame(value));
        }

        assert_eq!(timings.frame_count(), 3);

        for index in 0..STAGE_RENDER_TOTAL {
            let sample = timings.samples()[index];
            assert_eq!(sample.last_ms, 6.0, "stage {index}");
            assert_eq!(sample.avg_ms, 4.0, "stage {index}");
            assert_eq!(sample.min_ms, 2.0, "stage {index}");
            assert_eq!(sample.max_ms, 6.0, "stage {index}");
        }

        // The GPU stages were left at zero because no timestamps were supplied.
        for index in GPU_STAGE_START..TIMING_STAGES.len() {
            let sample = timings.samples()[index];
            assert_eq!(sample.last_ms, 0.0, "stage {index}");
            assert_eq!(sample.max_ms, 0.0, "stage {index}");
        }
    }

    #[test]
    fn frame_timings_ignores_malformed_frames() {
        let mut timings = FrameTimings::new();

        timings.record(&[1.0, 2.0]);
        timings.record(&vec![1.0; TIMING_STAGES.len() + 1]);
        timings.record(&[]);

        assert_eq!(timings.frame_count(), 0);
        assert!(timings.history().is_empty());
    }

    #[test]
    fn frame_timings_sanitizes_unusable_durations() {
        let mut timings = FrameTimings::new();
        let mut durations = frame(2.0);
        durations[STAGE_UPDATE] = f64::NAN;
        durations[STAGE_INPUT] = -4.0;

        timings.record(&durations);

        let update = timings.samples()[STAGE_UPDATE];
        let input = timings.samples()[STAGE_INPUT];
        assert_eq!(update.last_ms, 0.0, "a NaN duration records as zero");
        assert_eq!(input.last_ms, 0.0, "a negative duration records as zero");
        assert!(update.avg_ms.is_finite());
        assert!(input.avg_ms.is_finite());
    }

    #[test]
    fn gpu_stage_duration_rejects_implausible_pairs() {
        assert_eq!(gpu_stage_ms(0.0, 1_000_000.0), Some(1.0));
        assert_eq!(gpu_stage_ms(1_000_000.0, 1_000_000.0), Some(0.0));
        assert_eq!(gpu_stage_ms(2_000.0, 1_000.0), None, "reversed pair");
        assert_eq!(gpu_stage_ms(f64::NAN, 0.0), None, "non-finite pair");
        assert_eq!(gpu_stage_ms(0.0, f64::INFINITY), None, "infinite pair");
        assert_eq!(
            gpu_stage_ms(0.0, MAX_GPU_STAGE_MS * 1_000_000.0),
            Some(MAX_GPU_STAGE_MS),
            "the budget itself is still plausible"
        );
        assert_eq!(
            gpu_stage_ms(0.0, (MAX_GPU_STAGE_MS + 1.0) * 1_000_000.0),
            None,
            "a pair beyond the budget is rejected"
        );
    }

    #[test]
    fn frame_timings_history_is_capped_and_oldest_first() {
        let mut timings = FrameTimings::new();

        let total = FrameTimings::HISTORY_LEN + 10;
        for index in 0..total {
            timings.record(&frame(index as f64));
        }

        assert_eq!(timings.frame_count(), total as u64);
        assert_eq!(timings.render_ms().len(), FrameTimings::HISTORY_LEN);
        assert_eq!(timings.history().len(), FrameTimings::HISTORY_LEN);

        // Oldest retained sample is 10 frames back, newest is the last one.
        let render_ms = timings.render_ms();
        assert_eq!(*render_ms.front().expect("non-empty"), 10.0);
        assert_eq!(*render_ms.back().expect("non-empty"), (total - 1) as f32);

        let history = timings.history();
        assert_eq!(history[0][0], 10.0);
        assert_eq!(history[0].len(), TIMING_STAGES.len());
    }

    #[test]
    fn graph_history_respects_the_selected_window() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 1.0,
        };

        for index in 0..10 {
            timings.record_at(&frame(index as f64), index as f64 * 0.5, 16.0, config);
        }

        // Times are 0.0, 0.5, ... 4.5. A 1s window keeps 3.5, 4.0 and 4.5.
        assert_eq!(timings.history().len(), 3);
        assert_eq!(timings.render_ms().len(), 3);
        assert_eq!(timings.cdt_history().len(), 3);
        assert_eq!(
            timings.history_times().front().copied(),
            Some(3.5),
            "older frames are evicted"
        );
        assert_eq!(timings.cdt_history().back().copied(), Some(16.0));
    }

    #[test]
    fn disabling_graph_history_clears_it() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 10.0,
        };

        timings.record_at(&frame(1.0), 0.0, 16.0, config);
        assert_eq!(timings.history().len(), 1);

        timings.record_at(
            &frame(2.0),
            1.0,
            16.0,
            TimingsHistoryConfig {
                enabled: false,
                window_secs: 10.0,
            },
        );

        assert!(timings.history().is_empty());
        assert!(timings.render_ms().is_empty());
        assert!(timings.history_times().is_empty());
        assert!(timings.cdt_history().is_empty());
        assert_eq!(timings.frame_count(), 2, "cumulative stats still update");
    }

    #[test]
    fn window_start_returns_the_first_frame_inside_the_window() {
        let mut timings = FrameTimings::new();
        let config = TimingsHistoryConfig {
            enabled: true,
            window_secs: 10.0,
        };

        for index in 0..4 {
            timings.record_at(&frame(index as f64), index as f64 * 0.5, 0.0, config);
        }

        // Latest time is 1.5.
        assert_eq!(timings.window_start(10.0), 0);
        assert_eq!(timings.window_start(1.0), 1, "0.5 is the first >= 0.5");
        assert_eq!(timings.window_start(0.25), 3, "1.5 is the first >= 1.25");
    }

    #[test]
    fn frame_timings_clear_resets_stats_but_keeps_history() {
        let mut timings = FrameTimings::new();

        timings.record(&frame(2.0));
        timings.record(&frame(4.0));
        assert_eq!(timings.render_ms().len(), 2);

        timings.clear();

        assert_eq!(timings.frame_count(), 0);
        assert_eq!(timings.render_ms().len(), 2, "history should survive clear");
        assert_eq!(timings.samples()[0].avg_ms, 0.0);
        assert_eq!(timings.samples()[0].min_ms, 0.0);
        assert_eq!(timings.samples()[0].max_ms, 0.0);
        assert_eq!(timings.samples()[0].last_ms, 4.0, "last is untouched");

        // A fresh window restarts min/max from the first frame in it, rather
        // than carrying the previous window's extremes forward.
        timings.record(&frame(1.0));
        let sample = timings.samples()[0];
        assert_eq!(sample.avg_ms, 1.0);
        assert_eq!(sample.min_ms, 1.0);
        assert_eq!(sample.max_ms, 1.0);

        timings.record(&frame(3.0));
        let sample = timings.samples()[0];
        assert_eq!(sample.avg_ms, 2.0);
        assert_eq!(sample.min_ms, 1.0);
        assert_eq!(sample.max_ms, 3.0);
    }

    #[test]
    fn frame_timings_log_window_is_independent_of_accumulated_stats() {
        let mut timings = FrameTimings::new();

        // Not enough wall-clock time has passed, so nothing is logged yet.
        timings.record(&frame(2.0));
        assert!(timings.try_log().is_none());
        assert_eq!(timings.frame_count(), 1, "logging must not reset the stats");

        // Backdate the window so the next call logs.
        timings.last_print = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let logged = timings.try_log().expect("should log after the interval");

        assert_eq!(logged.len(), TIMING_STAGES.len());
        // The CPU stages were recorded; the GPU ones had no timestamps.
        for value in &logged[..STAGE_RENDER_TOTAL] {
            assert!(*value > 0.0);
        }
        for value in &logged[GPU_STAGE_START..] {
            assert_eq!(*value, 0.0);
        }

        // Window resets, accumulated statistics do not.
        assert_eq!(timings.window_count, 0);
        assert_eq!(timings.frame_count(), 1);
        assert_eq!(timings.samples()[0].avg_ms, 2.0);

        // And it won't log again until another second has passed.
        assert!(timings.try_log().is_none());
    }

    #[test]
    fn frame_timings_window_reports_distributions_and_cdt() {
        let mut timings = FrameTimings::new();

        for value in [1.0, 2.0, 3.0, 4.0, 100.0] {
            timings.record_at(
                &frame(value),
                value,
                value * 2.0,
                TimingsHistoryConfig::default(),
            );
        }
        timings.last_print = std::time::Instant::now() - std::time::Duration::from_secs(2);

        let window = timings.take_window(false).expect("window is ready");
        assert_eq!(window.frames, 5);
        assert_eq!(window.averages[0], 22.0);
        assert_eq!(window.min[0], 1.0);
        assert_eq!(window.max[0], 100.0);
        assert_eq!(window.p95[0], 100.0);
        assert_eq!(window.cdt_mean_ms, 44.0);
        assert_eq!(window.cdt_min_ms, 2.0);
        assert_eq!(window.cdt_max_ms, 200.0);
        assert_eq!(window.cdt_p95_ms, 200.0);
        assert_eq!(timings.window_count, 0);
    }

    #[test]
    fn frame_timings_window_is_available_without_console_logging() {
        let mut timings = FrameTimings::new();

        timings.record(&frame(2.0));
        timings.last_print = std::time::Instant::now() - std::time::Duration::from_secs(2);

        let averages = timings
            .try_log_window(false)
            .expect("CSV capture should receive the window");
        assert_eq!(averages[0], 2.0);
        assert_eq!(timings.window_count, 0);
    }

    #[test]
    fn frame_timings_disabled_log_resets_the_window_without_logging() {
        let mut timings = FrameTimings::new();

        timings.record(&frame(2.0));
        timings.last_print = std::time::Instant::now() - std::time::Duration::from_secs(2);

        assert!(timings.try_log_if(false).is_none());
        assert_eq!(timings.window_count, 0, "disabled logging still resets");
        assert_eq!(timings.frame_count(), 1, "accumulated stats are untouched");

        // Re-enabling starts a fresh one-second window rather than logging the
        // sample collected while logging was disabled.
        timings.record(&frame(4.0));
        assert!(timings.try_log_if(true).is_none());

        timings.last_print = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let logged = timings
            .try_log_if(true)
            .expect("should log after re-enabling");
        assert_eq!(logged[0], 4.0);
    }

    #[test]
    fn engine_events_push_drain() {
        let mut events = EngineEvents::default();
        events.push(EngineEvent::RequestClose);
        events.push(EngineEvent::CursorGrabbed(true));

        let drained = events.drain();
        assert_eq!(drained.len(), 2);
        assert!(events.is_empty());
    }

    #[test]
    fn engine_events_is_empty() {
        let mut events = EngineEvents::default();
        assert!(events.is_empty());

        events.push(EngineEvent::RequestRedraw);
        assert!(!events.is_empty());

        events.drain();
        assert!(events.is_empty());
    }

    #[test]
    fn engine_events_drain_takes_all() {
        let mut events = EngineEvents::default();
        for i in 0..10 {
            events.push(EngineEvent::ForceClose { exit_code: i });
        }
        let drained = events.drain();
        assert_eq!(drained.len(), 10);
        assert!(events.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Shared caches for model realization (mesh + material deduplication)
// ---------------------------------------------------------------------------

/// Shared mesh cache — maps `Arc<MeshDescriptor>` → `Mesh`.
/// Used by the model realization system to avoid re-uploading identical meshes.
/// Wrapped in `Arc` so it can be cloned for use in `Model::from_descriptor`.
pub type MeshCacheResource = Arc<
    std::sync::RwLock<
        ignit_core::cache::Cache<std::sync::Arc<ignit_mesh::MeshDescriptor>, ignit_mesh::Mesh>,
    >,
>;

/// Shared material cache — maps `Arc<MaterialShaderDescriptor>` → `MaterialShader`.
/// Used by the model realization system to avoid re-creating identical materials.
/// Wrapped in `Arc` so it can be cloned for use in `Model::from_descriptor`.
pub type MaterialCacheResource = Arc<
    std::sync::RwLock<
        ignit_core::cache::Cache<
            std::sync::Arc<ignit_material_shader::MaterialShaderDescriptor>,
            ignit_material_shader::MaterialShader,
        >,
    >,
>;

/// Device-wide render pipeline cache shared by realized materials.
#[derive(Debug, Clone, Default)]
pub struct PipelineCacheResource(pub Arc<std::sync::Mutex<ignit_material_shader::PipelineCache>>);

/// Current surface texture format (set on resume/resize).
#[derive(Debug, Clone, Copy)]
pub struct SurfaceFormatResource(pub wgpu::TextureFormat);

/// Scene-color format the renderer was created with.
///
/// Material and skybox pipelines must target this format, so it is kept in a
/// resource instead of being recomputed from live settings (the renderer fixes
/// its scene-color format when it is created).
#[derive(Debug, Clone, Copy)]
pub struct SceneColorFormatResource(pub wgpu::TextureFormat);

/// Unified light GPU buffer — all lights packed into a single storage buffer.
/// Rebuilt by `realize_lights` when any light is dirty.
#[derive(Debug, Clone)]
pub struct LightBufferResource(pub Option<Arc<wgpu::Buffer>>);

/// Current world environment descriptor (singleton).
/// Set by the environment system when the user changes the HDRI/skybox.
#[derive(Debug, Clone)]
pub struct EnvironmentDescriptorResource(
    pub Option<ignit_world_environment::WorldEnvironmentDescriptor>,
);

/// How a skinned model is deformed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkinningMode {
    /// Use compute skinning when the device path is available, CPU otherwise.
    #[default]
    Auto,
    /// Deform vertices on the CPU and upload them.
    Cpu,
    /// Deform vertices in a compute shader.
    Compute,
}

impl SkinningMode {
    /// Every skinning mode, in display order.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Cpu, Self::Compute];

    /// Human-readable label for this skinning mode.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Cpu => "CPU",
            Self::Compute => "Compute",
        }
    }
}

/// Number of layers in the shadow depth array, for debug UI selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowLayerCount(pub u32);

/// Number of point-light cube shadow faces, for debug UI selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowCubeFaceCount(pub u32);

/// Shadow comparison-tap quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShadowPcf {
    /// One tap: fastest, intended for low-end or large kernels.
    One,
    /// Four taps in a 2x2 pattern.
    Four,
    /// Nine taps in a wider 3x3 disk, the default.
    #[default]
    Nine,
    /// Sixteen taps in a 4x4 grid for smoother large shadow edges.
    Sixteen,
}

impl ShadowPcf {
    /// Every shadow PCF quality, in ascending tap order.
    pub const ALL: [Self; 4] = [Self::One, Self::Four, Self::Nine, Self::Sixteen];

    /// Number of comparison taps per sample.
    pub const fn taps(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Four => 4,
            Self::Nine => 9,
            Self::Sixteen => 16,
        }
    }

    /// Human-readable label for this PCF quality.
    pub const fn label(self) -> &'static str {
        match self {
            Self::One => "1 tap",
            Self::Four => "4 taps",
            Self::Nine => "9 taps",
            Self::Sixteen => "16 taps",
        }
    }
}

/// Shadow rendering quality settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowSettings {
    /// Shadow comparison-tap quality; the default is the wider 9-tap kernel.
    pub pcf: ShadowPcf,
}

/// Drives a dynamic generated sky.
///
/// Insert this resource to opt a generated sky into time-of-day animation and
/// manual control. The engine updates the environment descriptor from it; the
/// Debug UI edits the same resource.
#[derive(Debug, Clone, Copy)]
pub struct SkyClock {
    /// Hours since midnight, 0..24.
    pub hours: f32,
    /// Sun azimuth in radians.
    pub azimuth: f32,
    /// Hours advanced per real second.
    pub speed: f32,
    /// Whether time stands still.
    pub paused: bool,
    /// Accumulated cloud drift in noise cells, world XZ.
    ///
    /// Integrated from the layer's wind velocity while the clock runs, so
    /// changing the wind speed does not jump the deck.
    pub cloud_drift: [f32; 2],
}

impl Default for SkyClock {
    fn default() -> Self {
        Self {
            hours: 14.0,
            azimuth: 0.0,
            // A full day/night cycle every twenty minutes.
            speed: 0.02,
            paused: false,
            cloud_drift: [0.0; 2],
        }
    }
}

/// Most recently realized world environment descriptor.
///
/// [`EnvironmentDescriptorResource`] is consumed when the environment is
/// realized, so controls that need to rebuild the descriptor keep a copy here.
#[derive(Debug, Clone, Default)]
pub struct EnvironmentDescriptorLast(
    pub Option<ignit_world_environment::WorldEnvironmentDescriptor>,
);

impl EnvironmentDescriptorLast {
    /// Cloud layer of a generated sky, if the descriptor has one.
    pub fn clouds(&self) -> Option<ignit_world_environment::CloudLayerParameters> {
        match self.0.as_ref()? {
            ignit_world_environment::WorldEnvironmentDescriptor::Generated {
                parameters: Some(parameters),
                ..
            } => Some(parameters.clouds),
            _ => None,
        }
    }

    /// Hours since midnight and sun azimuth, for a dynamic generated sky.
    pub fn dynamic_sky_time(&self) -> Option<(f32, f32)> {
        use ignit_world_environment::{SunPosition, WorldEnvironmentDescriptor};

        let WorldEnvironmentDescriptor::Generated {
            dynamic: true,
            parameters,
            ..
        } = self.0.as_ref()?
        else {
            return None;
        };

        let parameters = parameters.clone().unwrap_or_default();
        let hours = match parameters.sun_position {
            SunPosition::TimeOfDay { hours } => hours,
            SunPosition::Elevation { .. } => return None,
        };
        Some((hours, parameters.sun_azimuth))
    }

    /// A copy of the descriptor with the dynamic sky moved to `hours` and
    /// `azimuth`.
    pub fn with_dynamic_sky_time(
        &self,
        hours: f32,
        azimuth: f32,
    ) -> Option<ignit_world_environment::WorldEnvironmentDescriptor> {
        use ignit_world_environment::{SunPosition, WorldEnvironmentDescriptor};

        let WorldEnvironmentDescriptor::Generated {
            dynamic: true,
            parameters,
            ..
        } = self.0.as_ref()?
        else {
            return None;
        };

        let mut updated = self.0.clone()?;
        if let WorldEnvironmentDescriptor::Generated {
            parameters: updated_parameters,
            ..
        } = &mut updated
        {
            let mut parameters = parameters.clone().unwrap_or_default();
            parameters.sun_position = SunPosition::TimeOfDay { hours };
            parameters.sun_azimuth = azimuth;
            *updated_parameters = Some(parameters);
        }
        Some(updated)
    }
}

/// Realized world environment GPU state (IBL textures, skybox).
/// Created by `realize_environment` from the descriptor.
#[derive(Debug, Clone)]
pub struct EnvironmentGpuResource(pub Option<Arc<ignit_world_environment::WorldEnvironment>>);

/// GPU camera store — flat Vec indexed by entity.index.
/// CameraRealization on entities holds the index into this store.
/// This avoids the temporary-borrow problem with get_component_store.
pub struct CameraStore {
    cameras: Vec<Option<Arc<std::sync::RwLock<ignit_camera::Camera>>>>,
}

impl CameraStore {
    /// Creates an empty camera store.
    pub fn new() -> Self {
        Self {
            cameras: Vec::new(),
        }
    }

    /// Stores `camera` at `entity_idx`, growing the store as needed, and returns the index.
    pub fn insert(
        &mut self,
        entity_idx: usize,
        camera: Arc<std::sync::RwLock<ignit_camera::Camera>>,
    ) -> usize {
        if entity_idx >= self.cameras.len() {
            self.cameras.resize_with(entity_idx + 1, || None);
        }
        self.cameras[entity_idx] = Some(camera);
        entity_idx
    }

    /// Returns the camera stored at `entity_idx`, if any.
    pub fn get(&self, entity_idx: usize) -> Option<&Arc<std::sync::RwLock<ignit_camera::Camera>>> {
        self.cameras.get(entity_idx)?.as_ref()
    }

    /// Removes the camera stored at `entity_idx`, if present.
    pub fn remove(&mut self, entity_idx: usize) {
        if let Some(slot) = self.cameras.get_mut(entity_idx) {
            *slot = None;
        }
    }
}

impl Default for CameraStore {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for CameraStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CameraStore")
            .field("len", &self.cameras.len())
            .finish()
    }
}

/// IBL BRDF lookup texture — generated once, reused every frame.
/// Stored as the IblBrdf generator itself so we can borrow the texture ref.
pub struct IblBrdfResource(pub Option<ignit_ibl_brdf::IblBrdf>);

impl Clone for IblBrdfResource {
    fn clone(&self) -> Self {
        Self(None)
    }
}

impl std::fmt::Debug for IblBrdfResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IblBrdfResource")
            .field("has_brdf", &self.0.is_some())
            .finish()
    }
}

/// GPU culling state managed by the culling system.
///
/// `Some` holds the [`CullResources`](ignit_cull::CullResources) instance
/// (GPU buffers + pipelines)
/// after the first frame of culling. `None` means culling is not active.
///
/// The renderer reads from this resource to issue indirect draws.
#[derive(Debug)]
pub struct CullResource(pub Option<ignit_cull::CullResources>);

/// Queue of pending import tasks (glTF files to load).
#[derive(Debug, Default)]
pub struct ImportQueueResource(pub Vec<ignit_importer_gltf::ImportTask>);

impl ImportQueueResource {
    /// Appends an import task to the pending queue.
    pub fn push(&mut self, task: ignit_importer_gltf::ImportTask) {
        self.0.push(task);
    }
}

/// Results from completed imports, ready to be spawned as ECS entities.
#[derive(Debug, Default)]
pub struct ImportResultsResource(pub Vec<ignit_importer_gltf::ImportResult>);

/// The glTF importer — owns the rayon thread pool and mpsc channels.
/// Inserted as an ECS resource by the module during setup.
pub struct ImporterResource(pub ignit_importer_gltf::Importer);

impl ImporterResource {
    /// Creates an importer with a background pool limited to `allowed_parallel_tasks`.
    pub fn new(allowed_parallel_tasks: u8) -> Self {
        Self(ignit_importer_gltf::Importer::new(allowed_parallel_tasks))
    }
}

// SAFETY: Importer wraps Mutex<Receiver> + Sender + ThreadPool, all Send+Sync.
unsafe impl Send for ImporterResource {}
unsafe impl Sync for ImporterResource {}

impl std::fmt::Debug for ImporterResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImporterResource").finish()
    }
}

/// The frustum data captured when freezing.
///
/// See [`FrozenFrustum`].
#[derive(Debug, Clone)]
pub struct FrozenFrustumData {
    /// Frustum captured from the camera when freezing.
    pub frustum: ignit_camera::Frustum,
    /// Stored so the debug overlay can draw the frozen frustum wireframe
    /// without recomputing it from the planes.
    pub perspective_view_projection_matrix: cgmath::Matrix4<f32>,
}

/// A frozen frustum captured at a specific camera position.
///
/// When `Some`, the frustum culling system uses it instead of the live camera
/// frustum. This lets you move the camera around and see exactly which
/// instances are culled.
///
/// Press F4 (in the main loop) to toggle capture.
#[derive(Debug, Clone)]
pub struct FrozenFrustum(pub Option<FrozenFrustumData>);

/// Entity currently selected in the ECS debug panel.
///
/// The debug renderer uses it for the optional selection highlight. It is a
/// separate resource so `ignit_debug_render` does not need to depend on
/// `ignit_debug_ui`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DebugSelectedEntity(pub Option<ignit_ecs::Entity>);

/// Shadow slot data from the previous shadow pass, for debug visualisation.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowDebugData(pub ignit_shadow::ShadowGpuData);

// ---------------------------------------------------------------------------
// Light scheduling & shadow caching
// ---------------------------------------------------------------------------

/// Maximum number of lights in the GPU storage buffer.
/// Buffer is pre-allocated at MAX_LIGHTS * 64 bytes.
pub const MAX_LIGHTS: u32 = 256;

/// Default maximum number of shadow-casting lights to update per frame.
/// Configurable via [`StaggeredLightConfig`].
pub const DEFAULT_MAX_UPDATES_PER_FRAME: u32 = 1;

/// Tracks stable slot assignments for light entities in the GPU buffer.
///
/// When a light is first realized, it gets assigned the next free slot.
/// When removed, its slot is returned to the free list and the slot is
/// zeroed out (intensity=0) to disable it in the shader.
#[derive(Debug, Clone)]
pub struct LightSlotTracker {
    /// Slot assigned to each entity index.
    pub entity_to_slot: Vec<Option<u32>>,
    /// Slots released by removed entities and available for reuse.
    pub free_slots: Vec<u32>,
    /// Total number of slots allocated so far.
    pub slot_count: u32,
}

impl LightSlotTracker {
    /// Creates an empty slot tracker.
    pub fn new() -> Self {
        Self {
            entity_to_slot: Vec::new(),
            free_slots: Vec::new(),
            slot_count: 0,
        }
    }

    /// Assigns a free or new light slot to `entity_id` and returns it.
    pub fn allocate(&mut self, entity_id: usize) -> u32 {
        if let Some(slot) = self.free_slots.pop() {
            self.ensure_entity_idx(entity_id);
            self.entity_to_slot[entity_id] = Some(slot);
            slot
        } else {
            let slot = self.slot_count;
            self.slot_count += 1;
            self.ensure_entity_idx(entity_id);
            self.entity_to_slot[entity_id] = Some(slot);
            slot
        }
    }

    /// Releases the slot assigned to `entity_id`, returning it to the free list.
    pub fn free(&mut self, entity_id: usize) {
        if entity_id < self.entity_to_slot.len()
            && let Some(slot) = self.entity_to_slot[entity_id].take()
        {
            self.free_slots.push(slot);
        }
    }

    /// Returns the slot assigned to `entity_id`, if any.
    pub fn get(&self, entity_id: usize) -> Option<u32> {
        self.entity_to_slot.get(entity_id).copied().flatten()
    }

    fn ensure_entity_idx(&mut self, entity_id: usize) {
        if entity_id >= self.entity_to_slot.len() {
            self.entity_to_slot.resize(entity_id + 1, None);
        }
    }
}

impl Default for LightSlotTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Cached shadow-casting light state used for change detection.
///
/// Before rendering shadow maps, the current light state is compared
/// against this cache. If nothing changed, the shadow map is reused.
#[derive(Debug, Clone)]
pub struct ShadowCachedLightState {
    /// Cached world-space light position.
    pub position: cgmath::Vector3<f32>,
    /// Cached light direction.
    pub direction: cgmath::Vector3<f32>,
    /// Cached light type discriminant.
    pub light_type: u32,
    /// Cached outer cone angle for spot lights.
    pub outer_cone_angle: f32,
    /// Cached shadow depth bias.
    pub bias: f32,
    /// Cached number of directional shadow cascades.
    pub cascade_count: u32,
    /// Cached cascade split lambda.
    pub cascade_split_lambda: f32,
}

/// Range of shadow slots occupied by a single light.
///
/// Point lights consume 1 slot (with 6 cube faces handled internally),
/// directional lights consume `cascade_count` slots (CSM),
/// spot lights consume 1 slot.
#[derive(Debug, Clone, Copy)]
pub struct ShadowSlotRange {
    /// First shadow slot occupied by this light.
    pub first_slot: u32,
    /// Number of consecutive shadow slots used.
    pub slot_count: u32,
    /// First cube-shadow layer used by a point light.
    pub first_cube: u32,
}

/// Cross-frame cache of shadow slot assignments.
///
/// Maps `light_slot_index` → which shadow slots (and cube layers) the
/// light occupies. Also stores the last-known light state for change
/// detection — if nothing changed, the shadow map is reused without
/// re-rendering.
#[derive(Debug, Clone)]
pub struct ShadowMapCache {
    /// Shadow slot ranges keyed by light slot index.
    pub light_to_slots: HashMap<u32, ShadowSlotRange>,
    /// Last-known light state keyed by light slot index.
    pub last_state: HashMap<u32, ShadowCachedLightState>,
}

impl ShadowMapCache {
    /// Creates an empty shadow map cache.
    pub fn new() -> Self {
        Self {
            light_to_slots: HashMap::new(),
            last_state: HashMap::new(),
        }
    }
}

impl Default for ShadowMapCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Configures the per-frame budget for staggered light and shadow updates.
///
/// Insert as an ECS resource. Set `max_updates_per_frame` to control how
/// many shadow-casting lights are processed each frame. Remaining dirty
/// lights are deferred to subsequent frames.
#[derive(Debug, Clone)]
pub struct StaggeredLightConfig {
    /// Maximum number of shadow-casting lights updated per frame.
    pub max_updates_per_frame: u32,
}

impl Default for StaggeredLightConfig {
    fn default() -> Self {
        Self {
            max_updates_per_frame: DEFAULT_MAX_UPDATES_PER_FRAME,
        }
    }
}

/// Round-robin cursor for staggered light/shadow update processing.
/// Managed internally by the stagger system.
#[derive(Debug, Clone, Default)]
pub struct StaggerState {
    /// Round-robin cursor into the light list.
    pub round_robin_pos: usize,
    /// Entity indices of lights waiting for a staggered update.
    pub dirty_queue: Vec<usize>,
}

/// Set by `realize_lights` when new shadow-casting lights are created.
/// The module runtime reads this to inform the stagger system it should
/// perform a full bootstrap pass (all shadows dirty) that frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct NewLightBootstrap(pub bool);

// ---------------------------------------------------------------------------
// Volumetrics
// ---------------------------------------------------------------------------

/// Target world-space spacing between froxel depth slices for the desktop
/// quality tiers. Short light cones should not pop between slices as the
/// camera moves.
const TARGET_DEPTH_SLICE_SPACING: f32 = 0.45;
/// Upper bound for adaptive depth slices. The X/Y grid still follows the
/// selected quality tier.
const MAX_DEPTH_SLICES: u32 = 96;
/// Independent X/Y caps so the froxel count cannot scale with 4K resolution.
const MAX_GRID_X: u32 = 192;
const MAX_GRID_Y: u32 = 108;
/// Upper bound for the pre-integrated composite depth resolution. The froxel
/// grid is capped well below this; the extra headroom only applies to custom
/// quality tiers that ask for finer integration than their grid.
const MAX_INTEGRATION_STEPS: u32 = 512;

/// Froxel grid quality tier.
///
/// ```
/// use ignit_ecs_bridge::VolumetricQuality;
///
/// let grid = VolumetricQuality::Medium.grid(1920, 1080);
/// assert_eq!(grid, [240, 135, 64]);
/// assert_eq!(VolumetricQuality::Medium.composite_steps(), 48);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VolumetricQuality {
    /// Lowest-resolution desktop froxel grid.
    Low,
    /// Balanced desktop froxel grid.
    #[default]
    Medium,
    /// Highest-resolution desktop froxel grid.
    High,
    /// Reduced grid for mobile GPUs. The X/Y grid is deliberately coarser
    /// than Low, adaptive depth slicing is disabled at 48 slices, and the
    /// composite requests a minimum of 8 integration steps.
    Mobile,
    /// Explicit grid dimensions and minimum composite integration steps.
    Custom {
        /// Requested froxel grid width.
        grid_x: u32,
        /// Requested froxel grid height.
        grid_y: u32,
        /// Requested froxel grid depth.
        grid_z: u32,
        /// Minimum composite integration steps.
        composite_steps: u32,
    },
}

impl VolumetricQuality {
    /// Grid dimensions for a render resolution before adaptive depth slicing.
    ///
    /// Prefer [`Self::resolved_grid`] when the grid is needed for capture
    /// metadata or diagnostics: it applies the same depth-slice rule as the
    /// renderer.
    pub fn grid(self, width: u32, height: u32) -> [u32; 3] {
        match self {
            Self::Low => [(width / 12).max(16), (height / 12).max(9), 64],
            Self::Medium => [(width / 8).max(24), (height / 8).max(14), 64],
            Self::High => [(width / 4).max(48), (height / 4).max(27), 64],
            Self::Mobile => [(width / 20).max(32), (height / 20).max(20), 48],
            Self::Custom {
                grid_x,
                grid_y,
                grid_z,
                ..
            } => [grid_x.max(1), grid_y.max(1), grid_z.max(1)],
        }
    }

    /// Grid dimensions the renderer actually uses for a render resolution
    /// and integration distance.
    ///
    /// Desktop tiers scale depth slices with [`max_distance`](Self::grid) so
    /// short light cones keep the same sampling density over a longer range.
    /// Mobile and custom tiers keep their explicit depth resolution.
    pub fn resolved_grid(self, width: u32, height: u32, max_distance: f32) -> [u32; 3] {
        let mut grid = self.grid(width, height);
        if !matches!(self, Self::Custom { .. } | Self::Mobile) {
            let target = (max_distance.max(0.1) / TARGET_DEPTH_SLICE_SPACING).ceil() as u32;
            grid[2] = grid[2].max(target);
        }
        // Custom tiers keep their explicit dimensions; built-in tiers cap the
        // X/Y resolution so 4K frames do not pay for a proportionally larger
        // froxel volume.
        let (max_x, max_y) = match self {
            Self::Custom { .. } => (512, 512),
            _ => (MAX_GRID_X, MAX_GRID_Y),
        };
        [
            grid[0].clamp(1, max_x),
            grid[1].clamp(1, max_y),
            grid[2].clamp(1, MAX_DEPTH_SLICES),
        ]
    }

    /// Minimum depth integration steps for the pre-integrated composite.
    ///
    /// The renderer integrates at least at the froxel grid's native depth
    /// resolution, so this only raises the resolution for grids that are
    /// coarser than the tier's requested step count.
    pub fn composite_steps(self) -> u32 {
        match self {
            Self::Low => 32,
            Self::Medium => 48,
            Self::High => 64,
            Self::Mobile => 8,
            Self::Custom {
                composite_steps, ..
            } => composite_steps.max(1),
        }
    }

    /// Depth integration resolution used by the pre-integrated composite.
    ///
    /// The froxel grid is only a coarse sampling of the volume along the view
    /// ray. Integrating at exactly `grid_z` reads the slice centres, so the
    /// accumulated in-scattering jumps in slope at every slice boundary and
    /// reads as depth banding when a light moves. Integrate at three times the
    /// slice count, which restores the 0.15 m composite depth resolution the
    /// renderer had before the froxel grid was coarsened, while the cheaper
    /// injection grid stays as it is.
    pub fn integration_steps(self, width: u32, height: u32, max_distance: f32) -> u32 {
        self.resolved_grid(width, height, max_distance)[2]
            .saturating_mul(3)
            .max(self.composite_steps())
            .min(MAX_INTEGRATION_STEPS)
    }
}

/// Which cloud rendering tier is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudMode {
    /// No clouds.
    Off,
    /// Analytic, plane-projected deck evaluated by the sky shader.
    #[default]
    Sky,
    /// Raymarched volumetric cloud slab rendered by a dedicated renderer pass.
    ///
    /// The generated sky's analytic deck is cleared in this mode so the
    /// raymarched clouds are not drawn twice.
    Volume,
}

impl CloudMode {
    /// Every cloud mode, in display order.
    pub const ALL: [Self; 3] = [Self::Off, Self::Sky, Self::Volume];

    /// Human-readable label for this cloud mode.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sky => "Sky",
            Self::Volume => "Volume",
        }
    }
}

/// Sampling quality for the raymarched volumetric cloud pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudQuality {
    /// Fewest view and light steps; intended for low-end GPUs.
    Low,
    /// Balanced desktop step counts.
    #[default]
    Medium,
    /// Highest desktop step counts.
    High,
    /// Reduced step counts for mobile GPUs.
    Mobile,
}

impl CloudQuality {
    /// Every cloud quality tier, in display order.
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Mobile];

    /// Human-readable label for this quality tier.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Mobile => "Mobile",
        }
    }

    /// View-march steps through the cloud slab.
    pub const fn steps(self) -> u32 {
        match self {
            Self::Low => 16,
            Self::Medium => 32,
            Self::High => 48,
            Self::Mobile => 12,
        }
    }

    /// Light-march steps used for self-shadowing.
    pub const fn light_steps(self) -> u32 {
        match self {
            Self::Low => 2,
            Self::Medium => 3,
            Self::High => 4,
            Self::Mobile => 1,
        }
    }
}

/// Runtime control of clouds in a generated sky.
///
/// Insert this resource to turn clouds on. In [`CloudMode::Sky`] it overrides
/// [`GeneratedSkyParameters::clouds`](ignit_world_environment::GeneratedSkyParameters)
/// for the realized environment, including the specular IBL cube, so
/// reflections and ambient light match the sky. In [`CloudMode::Volume`] the
/// analytic sky deck is cleared and the renderer raymarches the layer with the
/// same parameters, including sun self-shadowing, temporal reprojection, and
/// cloud shadows on scene geometry.
///
/// Defaults to a light scattered deck in [`CloudMode::Sky`].
///
/// ```
/// use ignit_ecs_bridge::{CloudMode, CloudSettings};
///
/// let mut settings = CloudSettings::default();
/// assert_eq!(settings.mode, CloudMode::Sky);
/// assert!(settings.resolved_layer().coverage > 0.0);
/// assert!(settings.volumetric_layer().is_none());
///
/// settings.mode = CloudMode::Volume;
/// assert_eq!(settings.resolved_layer().coverage, 0.0);
/// assert!(settings.volumetric_layer().is_some());
///
/// settings.mode = CloudMode::Off;
/// assert_eq!(settings.resolved_layer().coverage, 0.0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudSettings {
    /// Which cloud mode applies.
    pub mode: CloudMode,
    /// Authored layer parameters; [`CloudMode::Off`] and [`CloudMode::Volume`]
    /// disable the analytic deck coverage.
    pub layer: CloudLayerParameters,
    /// Sampling quality of the raymarched cloud pass.
    pub quality: CloudQuality,
    /// Blend raymarched clouds with reprojected history when valid.
    pub temporal_history: bool,
    /// Strength of the raymarched cloud shadow cast on scene geometry,
    /// `0.0` (off) to `1.0` (full attenuation).
    pub shadow_strength: f32,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            mode: CloudMode::Sky,
            layer: CloudLayerParameters::scattered(),
            quality: CloudQuality::Medium,
            temporal_history: true,
            shadow_strength: 0.7,
        }
    }
}

impl CloudSettings {
    /// The layer this mode contributes to the generated sky.
    ///
    /// [`CloudMode::Off`] keeps the authored colours but disables coverage, so
    /// toggling the deck back on restores the previous look.
    /// [`CloudMode::Volume`] also clears the sky shader's deck because the
    /// renderer pass draws the same layer instead.
    pub fn resolved_layer(self) -> CloudLayerParameters {
        match self.mode {
            CloudMode::Off | CloudMode::Volume => CloudLayerParameters {
                coverage: 0.0,
                ..self.layer
            },
            CloudMode::Sky => self.layer,
        }
    }

    /// Layer parameters for the raymarched cloud pass, if [`CloudMode::Volume`]
    /// is active.
    pub fn volumetric_layer(self) -> Option<CloudLayerParameters> {
        match self.mode {
            CloudMode::Volume => Some(self.layer),
            CloudMode::Off | CloudMode::Sky => None,
        }
    }
}

/// Height fog plus froxel volumetric lighting settings.
///
/// Insert this resource into the ECS world to enable volumetrics. It is
/// disabled unless present and `enabled` is true.
#[derive(Debug, Clone, Copy)]
pub struct VolumetricSettings {
    /// Whether volumetric lighting and height fog are rendered.
    pub enabled: bool,
    /// Uniform base density.
    pub density: f32,
    /// Inscattering coefficient.
    pub scattering: f32,
    /// Extinction coefficient.
    pub extinction: f32,
    /// Henyey-Greenstein anisotropy in `[-0.95, 0.95]`.
    pub anisotropy: f32,
    /// World-space Y coordinate where the height fog layer starts. The layer
    /// has `height_density` at and below this height and decays above it.
    pub height_base: f32,
    /// Exponential falloff with height, in inverse world units.
    pub height_falloff: f32,
    /// Additional density at `height_base`.
    pub height_density: f32,
    /// Ambient fog color.
    pub ambient_color: [f32; 3],
    /// Multiplier for diffuse sky/IBL radiance added to the ambient fog term.
    pub environment_intensity: f32,
    /// Blend previous-frame froxel history to reduce temporal shimmer.
    pub temporal_history: bool,
    /// Stop integrating after this distance.
    pub max_distance: f32,
    /// Froxel grid quality tier.
    pub quality: VolumetricQuality,
}

impl Default for VolumetricSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            density: 0.015,
            scattering: 1.0,
            extinction: 1.0,
            anisotropy: 0.4,
            height_base: 0.0,
            height_falloff: 0.15,
            height_density: 0.03,
            ambient_color: [0.6, 0.7, 0.9],
            environment_intensity: 1.0,
            temporal_history: true,
            max_distance: 200.0,
            quality: VolumetricQuality::Medium,
        }
    }
}

/// Maximum number of planar reflector planes rendered in one frame.
///
/// The primary plane in [`PlanarReflectionSettings`] counts toward this limit.
pub const MAX_PLANAR_REFLECTORS: usize = 4;

/// One additional planar reflector plane in [`PlanarReflectionSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanarReflectionPlane {
    /// A point on the reflector plane in world space.
    pub plane_point: [f32; 3],
    /// Plane normal, pointing toward the reflective side.
    pub plane_normal: [f32; 3],
    /// Distance from the plane within which a surface counts as a reflector.
    pub plane_tolerance: f32,
}

impl Default for PlanarReflectionPlane {
    fn default() -> Self {
        Self {
            plane_point: [0.0, 0.0, 0.0],
            plane_normal: [0.0, 1.0, 0.0],
            plane_tolerance: 0.05,
        }
    }
}

/// Planar reflection settings.
///
/// When present and enabled, the renderer draws a mirrored view of the scene
/// for each reflector plane (up to [`MAX_PLANAR_REFLECTORS`]) into offscreen HDR
/// targets and uses them for polished surfaces lying on those planes.
/// Screen-space reflections keep running for every other surface, so the planar
/// passes fill the reflections that leave the screen.
///
/// Each plane must be single-sided and face toward the reflective side so the
/// reflected camera does not see the reflector itself. Geometry behind a plane
/// is not clipped; keep the scene in front of the reflector.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanarReflectionSettings {
    /// Whether the planar reflection passes are rendered.
    pub enabled: bool,
    /// A point on the primary reflector plane in world space.
    pub plane_point: [f32; 3],
    /// Primary plane normal, pointing toward the reflective side. Normalized by
    /// the renderer, so it does not have to be unit length here.
    pub plane_normal: [f32; 3],
    /// Distance from the primary plane within which a surface counts as a
    /// reflector.
    pub plane_tolerance: f32,
    /// Additional reflector planes, capped by [`MAX_PLANAR_REFLECTORS`].
    pub extra_planes: Vec<PlanarReflectionPlane>,
}

impl Default for PlanarReflectionSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            plane_point: [0.0, 0.0, 0.0],
            plane_normal: [0.0, 1.0, 0.0],
            plane_tolerance: 0.05,
            extra_planes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod performance_config_tests {
    use super::*;

    #[test]
    fn environment_switches_accept_common_spellings() {
        for enabled in ["1", "true", "yes", "on", "anything"] {
            assert!(parse_env_flag(enabled), "{enabled} should be enabled");
        }
        for disabled in ["", "0", "false", "no", "off", "  OFF  "] {
            assert!(!parse_env_flag(disabled), "{disabled:?} should be disabled");
        }
    }
}

#[cfg(test)]
mod volumetric_tests {
    use super::*;

    #[test]
    fn quality_tiers_scale_with_resolution() {
        assert_eq!(VolumetricQuality::Low.grid(1920, 1080), [160, 90, 64]);
        assert_eq!(VolumetricQuality::Medium.grid(1920, 1080), [240, 135, 64]);
        assert_eq!(VolumetricQuality::High.grid(1920, 1080), [480, 270, 64]);
        assert_eq!(VolumetricQuality::Mobile.grid(1920, 1080), [96, 54, 48]);
        assert_eq!(VolumetricQuality::Medium.composite_steps(), 48);
        assert_eq!(VolumetricQuality::Mobile.composite_steps(), 8);
    }

    #[test]
    fn integration_steps_restore_the_pre_coarsening_depth_resolution() {
        // The resolved grid has 67 depth slices at this range. Integrating at
        // three times that resolution restores the 0.15 m composite depth
        // resolution the renderer had before the froxel grid was coarsened.
        assert_eq!(
            VolumetricQuality::Low.integration_steps(1920, 1080, 30.0),
            201
        );
        // A short range leaves the Low grid at 64 slices, which also
        // supersamples.
        assert_eq!(
            VolumetricQuality::Low.integration_steps(1920, 1080, 8.0),
            192
        );
        // The mobile tier keeps its explicit 48 slices and supersamples too.
        assert_eq!(
            VolumetricQuality::Mobile.integration_steps(1920, 1080, 30.0),
            144
        );
        // Custom tiers can ask for more steps than three times their grid.
        assert_eq!(
            VolumetricQuality::Custom {
                grid_x: 64,
                grid_y: 36,
                grid_z: 8,
                composite_steps: 32,
            }
            .integration_steps(1920, 1080, 30.0),
            32
        );
    }

    #[test]
    fn resolved_grid_scales_depth_with_distance() {
        // 30 world units at the 0.45 slice spacing needs 67 slices.
        assert_eq!(
            VolumetricQuality::Low.resolved_grid(1920, 1080, 30.0),
            [160, 90, 67]
        );
        // A short range keeps the tier's base depth resolution.
        assert_eq!(
            VolumetricQuality::Low.resolved_grid(1920, 1080, 8.0),
            [160, 90, 64]
        );
        // 4K is capped independently of the render resolution.
        assert_eq!(
            VolumetricQuality::High.resolved_grid(3840, 2160, 30.0),
            [192, 108, 67]
        );
        // Mobile and custom tiers keep their explicit depth resolution.
        assert_eq!(
            VolumetricQuality::Mobile.resolved_grid(1920, 1080, 30.0),
            [96, 54, 48]
        );
        assert_eq!(
            VolumetricQuality::Custom {
                grid_x: 0,
                grid_y: 12,
                grid_z: 7,
                composite_steps: 0,
            }
            .resolved_grid(1920, 1080, 30.0),
            [1, 12, 7]
        );
    }

    #[test]
    fn custom_quality_uses_explicit_grid_and_steps() {
        let quality = VolumetricQuality::Custom {
            grid_x: 0,
            grid_y: 12,
            grid_z: 7,
            composite_steps: 0,
        };
        assert_eq!(quality.grid(1920, 1080), [1, 12, 7]);
        assert_eq!(quality.composite_steps(), 1);
    }

    #[test]
    fn shadow_pcf_defaults_to_nine_taps() {
        assert_eq!(ShadowPcf::default(), ShadowPcf::Nine);
        assert_eq!(ShadowPcf::One.taps(), 1);
        assert_eq!(ShadowPcf::Four.taps(), 4);
        assert_eq!(ShadowPcf::Nine.taps(), 9);
        assert_eq!(ShadowPcf::Sixteen.taps(), 16);
        assert_eq!(ShadowPcf::ALL.len(), 4);
    }

    #[test]
    fn settings_are_disabled_by_default() {
        assert!(!VolumetricSettings::default().enabled);
        let planar = PlanarReflectionSettings::default();
        assert!(!planar.enabled);
        assert_eq!(planar.plane_point, [0.0, 0.0, 0.0]);
        assert_eq!(planar.plane_normal, [0.0, 1.0, 0.0]);
    }

    fn dynamic_sky(
        hours: f32,
        azimuth: f32,
    ) -> ignit_world_environment::WorldEnvironmentDescriptor {
        use ignit_world_environment::{
            GeneratedSkyParameters, SunPosition, WorldEnvironmentDescriptor,
        };

        WorldEnvironmentDescriptor::Generated {
            cube_face_size: 32,
            sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
            custom_specular_mip_level_count: None,
            parameters: Some(GeneratedSkyParameters {
                sun_position: SunPosition::TimeOfDay { hours },
                sun_azimuth: azimuth,
                ..GeneratedSkyParameters::default()
            }),
            dynamic: true,
        }
    }

    #[test]
    fn dynamic_sky_time_round_trips_through_the_last_descriptor() {
        let last = EnvironmentDescriptorLast(Some(dynamic_sky(9.0, 0.5)));

        let (hours, azimuth) = last.dynamic_sky_time().expect("dynamic sky");
        assert!((hours - 9.0).abs() < 1e-6);
        assert!((azimuth - 0.5).abs() < 1e-6);

        let updated = last.with_dynamic_sky_time(20.0, 1.25).expect("updated");
        let updated = EnvironmentDescriptorLast(Some(updated));
        assert_eq!(updated.dynamic_sky_time(), Some((20.0, 1.25)));
    }

    #[test]
    fn static_environments_have_no_dynamic_sky_controls() {
        let last = EnvironmentDescriptorLast(Some(
            ignit_world_environment::WorldEnvironmentDescriptor::None,
        ));

        assert!(last.dynamic_sky_time().is_none());
        assert!(last.with_dynamic_sky_time(1.0, 0.0).is_none());
    }

    #[test]
    fn volumetric_cloud_mode_clears_the_sky_deck_and_requests_the_pass() {
        let mut settings = CloudSettings::default();
        assert_eq!(settings.mode, CloudMode::Sky);
        assert_eq!(settings.quality, CloudQuality::Medium);
        assert!(settings.temporal_history);
        assert!(settings.resolved_layer().coverage > 0.0);
        assert!(settings.volumetric_layer().is_none());

        settings.mode = CloudMode::Volume;
        assert_eq!(settings.resolved_layer().coverage, 0.0);
        assert!(settings.resolved_layer().thickness > 0.0);
        assert_eq!(settings.volumetric_layer(), Some(settings.layer));
        assert!(CloudMode::ALL.contains(&CloudMode::Volume));

        for (quality, steps, light_steps) in [
            (CloudQuality::Low, 16, 2),
            (CloudQuality::Medium, 32, 3),
            (CloudQuality::High, 48, 4),
            (CloudQuality::Mobile, 12, 1),
        ] {
            assert_eq!(quality.steps(), steps);
            assert_eq!(quality.light_steps(), light_steps);
        }
    }
}
