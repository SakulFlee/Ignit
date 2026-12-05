//! Backend-agnostic physics diagnostics.
//!
//! Backends publish this resource every frame so the debug UI can show body
//! counts and step cost without depending on Rapier.

use cgmath::Vector3;

/// A snapshot of the physics backend for the debug panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsDiagnostics {
    /// Registered bodies.
    pub body_count: usize,
    /// Bodies currently awake.
    pub awake: usize,
    /// Bodies currently asleep.
    pub sleeping: usize,
    /// Duration of the last fixed step (or all steps in a frame), in ms.
    pub step_ms: f32,
    /// World gravity in metres per second squared.
    pub gravity: Vector3<f32>,
    /// Whether the backend is 3D (`true`) or 2D (`false`).
    pub three_dimensional: bool,
    /// Bodies whose render pose was written this frame.
    pub writebacks: usize,
    /// Bodies whose render pose was unchanged and skipped.
    pub skipped_writebacks: usize,
}

impl Default for PhysicsDiagnostics {
    fn default() -> Self {
        Self {
            body_count: 0,
            awake: 0,
            sleeping: 0,
            step_ms: 0.0,
            gravity: Vector3::new(0.0, 0.0, 0.0),
            three_dimensional: false,
            writebacks: 0,
            skipped_writebacks: 0,
        }
    }
}

impl PhysicsDiagnostics {
    pub fn body_count(&self) -> usize {
        self.body_count
    }

    /// A one-line summary for the debug panel.
    pub fn summary(&self) -> String {
        format!(
            "{} bodies, {} awake, {} sleeping, {:.2} ms",
            self.body_count, self.awake, self.sleeping, self.step_ms
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_includes_counts_and_time() {
        let diagnostics = PhysicsDiagnostics {
            body_count: 12,
            awake: 9,
            sleeping: 3,
            step_ms: 0.42,
            gravity: Vector3::new(0.0, -9.81, 0.0),
            three_dimensional: true,
            writebacks: 4,
            skipped_writebacks: 5,
        };

        let summary = diagnostics.summary();
        assert!(summary.contains("12 bodies"));
        assert!(summary.contains("9 awake"));
        assert!(summary.contains("3 sleeping"));
        assert!(summary.contains("0.42 ms"));
    }
}
