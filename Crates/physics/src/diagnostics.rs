//! Backend-agnostic physics diagnostics.
//!
//! Backends publish this resource every frame so the debug panels can show body
//! counts, phase timings, and solver workload without depending on Rapier.
//!
//! [`PhysicsDiagnostics`] is the backend-agnostic payload. The 2D and 3D
//! modules publish it inside [`PhysicsDiagnostics2D`] and
//! [`PhysicsDiagnostics3D`] so both backends can be registered at the same time.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};

use cgmath::Vector3;

/// Timings for the individual stages Rapier measured during the last frame.
///
/// Every stage is summed over all fixed substeps simulated in the frame. They
/// are only meaningful when Rapier's `profiler` feature is enabled (the
/// backends enable it); a backend that cannot measure stages leaves them at
/// zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PhysicsStageTimings {
    /// Dynamic and kinematic body update.
    pub update_ms: f32,
    /// Broad-phase collision detection.
    pub broad_phase_ms: f32,
    /// Narrow-phase contact generation.
    pub narrow_phase_ms: f32,
    /// Island construction and sleep handling.
    pub island_ms: f32,
    /// Constraint solving.
    pub solver_ms: f32,
    /// Continuous collision detection.
    pub ccd_ms: f32,
}

impl PhysicsStageTimings {
    /// Total of the measured stages, in milliseconds.
    pub fn total_ms(&self) -> f32 {
        self.update_ms
            + self.broad_phase_ms
            + self.narrow_phase_ms
            + self.island_ms
            + self.solver_ms
            + self.ccd_ms
    }
}

/// A snapshot of the last physics frame for the debug panels.
///
/// The module fills the phase timings and writeback/event counters; the
/// backend fills the body, collider, and solver data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsDiagnostics {
    /// Registered bodies.
    pub body_count: usize,
    /// Bodies currently awake.
    pub awake: usize,
    /// Bodies currently asleep.
    pub sleeping: usize,
    /// Registered colliders.
    pub collider_count: usize,
    /// Registered kinematic character controllers.
    pub character_count: usize,
    /// Fixed substeps simulated this frame.
    pub substeps: u32,
    /// Duration of all fixed substeps in the frame, in ms.
    pub step_ms: f32,
    /// Whole-system duration for the frame, in ms.
    pub frame_ms: f32,
    /// Time spent registering new bodies, in ms.
    pub register_ms: f32,
    /// Time spent applying gameplay intent, in ms.
    pub prepare_ms: f32,
    /// Time spent writing poses back to the ECS, in ms.
    pub writeback_ms: f32,
    /// Time spent draining and publishing events, in ms.
    pub events_ms: f32,
    /// Rapier stage breakdown, summed over the frame's substeps.
    pub stage: PhysicsStageTimings,
    /// World gravity in metres per second squared.
    pub gravity: Vector3<f32>,
    /// Whether the backend is 3D (`true`) or 2D (`false`).
    pub three_dimensional: bool,
    /// Bodies whose render pose was written this frame.
    pub writebacks: usize,
    /// Bodies whose render pose was unchanged and skipped.
    pub skipped_writebacks: usize,
    /// Collision start/stop events published this frame.
    pub collision_events: usize,
    /// Contact-force events published this frame.
    pub contact_events: usize,
    /// Contact pairs tracked by the narrow phase, summed over the substeps.
    pub contact_pairs: usize,
    /// Solver contacts, summed over the substeps.
    pub contacts: usize,
    /// Solver constraints, summed over the substeps.
    pub constraints: usize,
}

impl Default for PhysicsDiagnostics {
    fn default() -> Self {
        Self {
            body_count: 0,
            awake: 0,
            sleeping: 0,
            collider_count: 0,
            character_count: 0,
            substeps: 0,
            step_ms: 0.0,
            frame_ms: 0.0,
            register_ms: 0.0,
            prepare_ms: 0.0,
            writeback_ms: 0.0,
            events_ms: 0.0,
            stage: PhysicsStageTimings::default(),
            gravity: Vector3::new(0.0, 0.0, 0.0),
            three_dimensional: false,
            writebacks: 0,
            skipped_writebacks: 0,
            collision_events: 0,
            contact_events: 0,
            contact_pairs: 0,
            contacts: 0,
            constraints: 0,
        }
    }
}

impl PhysicsDiagnostics {
    /// Number of registered physics bodies.
    pub fn body_count(&self) -> usize {
        self.body_count
    }

    /// `"2D"` or `"3D"`.
    pub fn backend_label(&self) -> &'static str {
        if self.three_dimensional { "3D" } else { "2D" }
    }

    /// A one-line summary of the body and collider counts.
    pub fn counts_summary(&self) -> String {
        format!(
            "{} bodies ({} awake, {} sleeping), {} colliders, {} characters, {} substeps",
            self.body_count,
            self.awake,
            self.sleeping,
            self.collider_count,
            self.character_count,
            self.substeps,
        )
    }

    /// A one-line summary of the body and collider counts plus frame timings.
    pub fn summary(&self) -> String {
        format!(
            "{} bodies ({} awake, {} sleeping), {} colliders, {} characters, {} substeps, {:.2} ms step / {:.2} ms frame",
            self.body_count,
            self.awake,
            self.sleeping,
            self.collider_count,
            self.character_count,
            self.substeps,
            self.step_ms,
            self.frame_ms,
        )
    }

    /// A one-line breakdown of the frame's phases.
    pub fn timing_summary(&self) -> String {
        format!(
            "frame {:.2} ms: register {:.2}, prepare {:.2}, step {:.2}, writeback {:.2}, events {:.2}",
            self.frame_ms,
            self.register_ms,
            self.prepare_ms,
            self.step_ms,
            self.writeback_ms,
            self.events_ms,
        )
    }

    /// A one-line breakdown of Rapier's stages.
    pub fn stage_summary(&self) -> String {
        format!(
            "stages: update {:.2}, broad {:.2}, narrow {:.2}, island {:.2}, solver {:.2}, ccd {:.2} ms",
            self.stage.update_ms,
            self.stage.broad_phase_ms,
            self.stage.narrow_phase_ms,
            self.stage.island_ms,
            self.stage.solver_ms,
            self.stage.ccd_ms,
        )
    }

    /// A one-line summary of solver workload, writebacks, and events.
    pub fn work_summary(&self) -> String {
        format!(
            "{} contact pairs, {} contacts, {} constraints · writeback {} changed / {} skipped · {} collision / {} contact events",
            self.contact_pairs,
            self.contacts,
            self.constraints,
            self.writebacks,
            self.skipped_writebacks,
            self.collision_events,
            self.contact_events,
        )
    }
}

/// One timing metric the Performance panel shows as a physics row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PhysicsTimingMetric {
    /// Whole-system frame duration.
    Frame,
    /// Body and collider registration.
    Register,
    /// Gameplay-intent preparation.
    Prepare,
    /// All fixed substeps.
    Step,
    /// Pose writeback.
    Writeback,
    /// Event draining and publishing.
    Events,
    /// Rapier body update.
    Update,
    /// Rapier broad phase.
    BroadPhase,
    /// Rapier narrow phase.
    NarrowPhase,
    /// Rapier island construction.
    Island,
    /// Rapier constraint solving.
    Solver,
    /// Rapier continuous collision detection.
    Ccd,
}

impl PhysicsTimingMetric {
    /// Every metric, in the order the panel shows them.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Frame,
        Self::Register,
        Self::Prepare,
        Self::Step,
        Self::Writeback,
        Self::Events,
        Self::Update,
        Self::BroadPhase,
        Self::NarrowPhase,
        Self::Island,
        Self::Solver,
        Self::Ccd,
    ];

    /// Number of metrics in [`Self::ALL`].
    pub const COUNT: usize = 12;

    /// The row and graph label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Register => "register",
            Self::Prepare => "prepare",
            Self::Step => "step",
            Self::Writeback => "writeback",
            Self::Events => "events",
            Self::Update => "update",
            Self::BroadPhase => "broad",
            Self::NarrowPhase => "narrow",
            Self::Island => "island",
            Self::Solver => "solver",
            Self::Ccd => "ccd",
        }
    }

    /// Reads this metric from a diagnostics snapshot.
    pub fn value(self, diagnostics: &PhysicsDiagnostics) -> f32 {
        match self {
            Self::Frame => diagnostics.frame_ms,
            Self::Register => diagnostics.register_ms,
            Self::Prepare => diagnostics.prepare_ms,
            Self::Step => diagnostics.step_ms,
            Self::Writeback => diagnostics.writeback_ms,
            Self::Events => diagnostics.events_ms,
            Self::Update => diagnostics.stage.update_ms,
            Self::BroadPhase => diagnostics.stage.broad_phase_ms,
            Self::NarrowPhase => diagnostics.stage.narrow_phase_ms,
            Self::Island => diagnostics.stage.island_ms,
            Self::Solver => diagnostics.stage.solver_ms,
            Self::Ccd => diagnostics.stage.ccd_ms,
        }
    }
}

/// One metric's rolling statistics.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PhysicsTimingSample {
    /// The most recent frame's duration, in milliseconds.
    pub last_ms: f32,
    /// Mean duration since the last reset.
    pub avg_ms: f32,
    /// Smallest duration since the last reset.
    pub min_ms: f32,
    /// Largest duration since the last reset.
    pub max_ms: f32,
}

/// Per-frame physics timing history for the Performance panel.
///
/// The module records this every frame. Graph history only grows while the
/// debug overlay requests it through `TimingsHistoryConfig`; cumulative
/// last/avg/min/max statistics always update.
#[derive(Debug, Clone, Default)]
pub struct PhysicsTimingHistory {
    samples: [PhysicsTimingSample; PhysicsTimingMetric::COUNT],
    totals: [f64; PhysicsTimingMetric::COUNT],
    count: u64,
    /// Per-frame metric values, oldest first.
    history: VecDeque<Vec<f32>>,
    /// Time of each retained graph frame, oldest first.
    history_times: VecDeque<f64>,
}

impl PhysicsTimingHistory {
    /// Hard cap on retained graph frames, matching `FrameTimings`.
    pub const HISTORY_LEN: usize = 16_384;

    /// Records one frame's diagnostics.
    ///
    /// `window_secs` is `Some` while graph history should be retained and
    /// `None` while it should be cleared.
    pub fn record(
        &mut self,
        diagnostics: &PhysicsDiagnostics,
        elapsed: f64,
        window_secs: Option<f64>,
    ) {
        self.count += 1;

        let mut values = Vec::with_capacity(PhysicsTimingMetric::COUNT);
        for (index, metric) in PhysicsTimingMetric::ALL.iter().enumerate() {
            let value = metric.value(diagnostics);
            values.push(value);

            self.totals[index] += value as f64;
            let sample = &mut self.samples[index];
            sample.last_ms = value;
            sample.avg_ms = (self.totals[index] / self.count as f64) as f32;
            if self.count == 1 {
                sample.min_ms = value;
                sample.max_ms = value;
            } else {
                sample.min_ms = sample.min_ms.min(value);
                sample.max_ms = sample.max_ms.max(value);
            }
        }

        let Some(window_secs) = window_secs else {
            if !self.history.is_empty() {
                self.history.clear();
                self.history_times.clear();
            }
            return;
        };

        self.history.push_back(values);
        self.history_times.push_back(elapsed);

        while self.history.len() > Self::HISTORY_LEN {
            self.history.pop_front();
            self.history_times.pop_front();
        }

        if window_secs.is_finite() {
            let cutoff = elapsed - window_secs.max(0.0);
            while self
                .history_times
                .front()
                .is_some_and(|time| *time < cutoff)
            {
                self.history.pop_front();
                self.history_times.pop_front();
            }
        }
    }

    /// The per-metric rolling statistics.
    pub fn samples(&self) -> &[PhysicsTimingSample] {
        &self.samples
    }

    /// Per-frame metric values, oldest first.
    pub fn history(&self) -> &VecDeque<Vec<f32>> {
        &self.history
    }

    /// Timestamps of the retained graph frames, oldest first.
    pub fn history_times(&self) -> &VecDeque<f64> {
        &self.history_times
    }

    /// Number of frames accumulated since the last reset.
    pub fn frame_count(&self) -> u64 {
        self.count
    }

    /// The first retained frame that falls within the last `seconds` seconds.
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

    /// Resets the cumulative statistics, keeping the retained graph history.
    pub fn clear(&mut self) {
        self.totals.iter_mut().for_each(|total| *total = 0.0);
        self.count = 0;
        self.samples.iter_mut().for_each(|sample| {
            sample.avg_ms = 0.0;
            sample.min_ms = 0.0;
            sample.max_ms = 0.0;
        });
    }
}

/// The diagnostics resource published by the 2D physics module.
#[derive(Debug, Clone, Default)]
pub struct PhysicsDiagnostics2D {
    /// The latest frame's snapshot.
    pub last: PhysicsDiagnostics,
    /// Per-frame timing history for the Performance panel.
    pub history: PhysicsTimingHistory,
}

/// The diagnostics resource published by the 3D physics module.
#[derive(Debug, Clone)]
pub struct PhysicsDiagnostics3D {
    /// The latest frame's snapshot.
    pub last: PhysicsDiagnostics,
    /// Per-frame timing history for the Performance panel.
    pub history: PhysicsTimingHistory,
}

impl Default for PhysicsDiagnostics3D {
    fn default() -> Self {
        Self {
            last: PhysicsDiagnostics {
                three_dimensional: true,
                ..Default::default()
            },
            history: PhysicsTimingHistory::default(),
        }
    }
}

macro_rules! impl_diagnostics_resource {
    ($name:ident) => {
        impl $name {
            /// The latest frame's snapshot.
            pub fn get(&self) -> &PhysicsDiagnostics {
                &self.last
            }
        }

        impl Deref for $name {
            type Target = PhysicsDiagnostics;

            fn deref(&self) -> &Self::Target {
                &self.last
            }
        }

        impl DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.last
            }
        }

        impl From<PhysicsDiagnostics> for $name {
            fn from(diagnostics: PhysicsDiagnostics) -> Self {
                Self {
                    last: diagnostics,
                    history: PhysicsTimingHistory::default(),
                }
            }
        }
    };
}

impl_diagnostics_resource!(PhysicsDiagnostics2D);
impl_diagnostics_resource!(PhysicsDiagnostics3D);

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PhysicsDiagnostics {
        PhysicsDiagnostics {
            body_count: 12,
            awake: 9,
            sleeping: 3,
            collider_count: 14,
            character_count: 1,
            substeps: 2,
            step_ms: 0.42,
            frame_ms: 0.71,
            register_ms: 0.02,
            prepare_ms: 0.03,
            writeback_ms: 0.18,
            events_ms: 0.01,
            stage: PhysicsStageTimings {
                update_ms: 0.04,
                broad_phase_ms: 0.05,
                narrow_phase_ms: 0.1,
                island_ms: 0.02,
                solver_ms: 0.2,
                ccd_ms: 0.01,
            },
            gravity: Vector3::new(0.0, -9.81, 0.0),
            three_dimensional: true,
            writebacks: 4,
            skipped_writebacks: 5,
            collision_events: 2,
            contact_events: 3,
            contact_pairs: 6,
            contacts: 7,
            constraints: 8,
        }
    }

    #[test]
    fn summary_includes_counts_and_times() {
        let summary = sample().summary();
        assert!(summary.contains("12 bodies"));
        assert!(summary.contains("9 awake"));
        assert!(summary.contains("3 sleeping"));
        assert!(summary.contains("14 colliders"));
        assert!(summary.contains("0.42 ms step"));
        assert!(summary.contains("0.71 ms frame"));
    }

    #[test]
    fn timing_summary_includes_every_phase() {
        let summary = sample().timing_summary();
        for label in ["register", "prepare", "step", "writeback", "events"] {
            assert!(summary.contains(label), "missing {label}: {summary}");
        }
    }

    #[test]
    fn stage_summary_includes_every_rapier_stage() {
        let summary = sample().stage_summary();
        for label in ["update", "broad", "narrow", "island", "solver", "ccd"] {
            assert!(summary.contains(label), "missing {label}: {summary}");
        }
        assert!((sample().stage.total_ms() - 0.42).abs() < 1.0e-5);
    }

    #[test]
    fn work_summary_includes_writebacks_and_events() {
        let summary = sample().work_summary();
        assert!(summary.contains("6 contact pairs"));
        assert!(summary.contains("4 changed / 5 skipped"));
        assert!(summary.contains("2 collision / 3 contact events"));
    }

    #[test]
    fn resources_deref_to_the_snapshot() {
        let resource = PhysicsDiagnostics3D::from(sample());
        assert_eq!(resource.body_count, 12);
        assert_eq!(resource.get().backend_label(), "3D");

        let mut resource = PhysicsDiagnostics3D::from(sample());
        resource.three_dimensional = false;
        assert_eq!(resource.body_count, 12);
        assert_eq!(resource.get().backend_label(), "2D");

        let resource = PhysicsDiagnostics2D::from(PhysicsDiagnostics {
            three_dimensional: false,
            ..Default::default()
        });
        assert_eq!(resource.get().backend_label(), "2D");

        assert_eq!(PhysicsDiagnostics2D::default().get().backend_label(), "2D");
        assert_eq!(PhysicsDiagnostics3D::default().get().backend_label(), "3D");
    }

    #[test]
    fn timing_metrics_map_to_diagnostics_fields() {
        let diagnostics = sample();
        assert_eq!(PhysicsTimingMetric::Frame.value(&diagnostics), 0.71);
        assert_eq!(PhysicsTimingMetric::Register.value(&diagnostics), 0.02);
        assert_eq!(PhysicsTimingMetric::Step.value(&diagnostics), 0.42);
        assert_eq!(PhysicsTimingMetric::BroadPhase.value(&diagnostics), 0.05);
        assert_eq!(PhysicsTimingMetric::Solver.value(&diagnostics), 0.2);
        assert_eq!(PhysicsTimingMetric::ALL.len(), PhysicsTimingMetric::COUNT);
    }

    #[test]
    fn timing_history_tracks_rolling_stats_and_window() {
        let mut history = PhysicsTimingHistory::default();
        let mut first = sample();
        first.frame_ms = 1.0;
        let mut second = sample();
        second.frame_ms = 3.0;

        history.record(&first, 0.0, Some(10.0));
        history.record(&second, 0.5, Some(10.0));

        assert_eq!(PhysicsTimingMetric::ALL[0], PhysicsTimingMetric::Frame);
        let frame = history.samples()[0];
        assert_eq!(frame.last_ms, 3.0);
        assert!((frame.avg_ms - 2.0).abs() < 1.0e-6);
        assert_eq!(frame.min_ms, 1.0);
        assert_eq!(frame.max_ms, 3.0);
        assert_eq!(history.frame_count(), 2);
        assert_eq!(history.history().len(), 2);
        assert_eq!(history.window_start(0.1), 1);

        history.record(&second, 0.6, None);
        assert!(history.history().is_empty());
        assert_eq!(history.samples()[0].last_ms, 3.0);
    }
}
