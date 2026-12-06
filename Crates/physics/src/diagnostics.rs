//! Backend-agnostic physics diagnostics.
//!
//! Backends publish this resource every frame so the debug panels can show body
//! counts, phase timings, and solver workload without depending on Rapier.
//!
//! [`PhysicsDiagnostics`] is the backend-agnostic payload. The 2D and 3D
//! modules publish it inside [`PhysicsDiagnostics2D`] and
//! [`PhysicsDiagnostics3D`] so both backends can be registered at the same time.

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
    pub fn body_count(&self) -> usize {
        self.body_count
    }

    /// `"2D"` or `"3D"`.
    pub fn backend_label(&self) -> &'static str {
        if self.three_dimensional { "3D" } else { "2D" }
    }

    /// A one-line summary of the body and collider counts.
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

/// The diagnostics resource published by the 2D physics module.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PhysicsDiagnostics2D(pub PhysicsDiagnostics);

/// The diagnostics resource published by the 3D physics module.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsDiagnostics3D(pub PhysicsDiagnostics);

impl Default for PhysicsDiagnostics3D {
    fn default() -> Self {
        Self(PhysicsDiagnostics {
            three_dimensional: true,
            ..Default::default()
        })
    }
}

macro_rules! impl_diagnostics_resource {
    ($name:ident) => {
        impl $name {
            /// The wrapped snapshot.
            pub fn get(&self) -> &PhysicsDiagnostics {
                &self.0
            }
        }

        impl Deref for $name {
            type Target = PhysicsDiagnostics;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.0
            }
        }

        impl From<PhysicsDiagnostics> for $name {
            fn from(diagnostics: PhysicsDiagnostics) -> Self {
                Self(diagnostics)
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
}
