//! Backend-agnostic debug geometry collection.
//!
//! Both backends emit collider wireframes, contact normals, and query hits into
//! a [`DebugLines`] buffer. The buffer can be switched off at runtime, in which
//! case pushes are dropped immediately and cost nothing to render.
//!
//! The render adapters (world-2D lines, 3D debug lines) read the buffer and
//! upload it; this module only owns the data.

use cgmath::{InnerSpace, Point2, Point3};

/// A world-space line for 2D debug rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebugLine2D {
    /// Start point in world space.
    pub from: Point2<f32>,
    /// End point in world space.
    pub to: Point2<f32>,
    /// Linear RGBA colour.
    pub color: [f32; 4],
}

impl DebugLine2D {
    /// Creates a 2D debug line from `from` to `to`.
    pub fn new(from: Point2<f32>, to: Point2<f32>, color: [f32; 4]) -> Self {
        Self { from, to, color }
    }

    /// Length of the line in world units.
    pub fn length(&self) -> f32 {
        (self.to - self.from).magnitude()
    }
}

/// A world-space line for 3D debug rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebugLine3D {
    /// Start point in world space.
    pub from: Point3<f32>,
    /// End point in world space.
    pub to: Point3<f32>,
    /// Linear RGBA colour.
    pub color: [f32; 4],
}

impl DebugLine3D {
    /// Creates a 3D debug line from `from` to `to`.
    pub fn new(from: Point3<f32>, to: Point3<f32>, color: [f32; 4]) -> Self {
        Self { from, to, color }
    }

    /// Length of the line in world units.
    pub fn length(&self) -> f32 {
        (self.to - self.from).magnitude()
    }
}

/// A runtime-switchable collection of debug lines.
///
/// The buffer is cleared at the start of every physics step by the backend, so
/// it always reflects the current frame.
#[derive(Debug, Clone)]
pub struct DebugLines<L> {
    enabled: bool,
    lines: Vec<L>,
}

impl<L> Default for DebugLines<L> {
    fn default() -> Self {
        Self::new(true)
    }
}

impl<L> DebugLines<L> {
    /// Creates a buffer, optionally enabled from the start.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            lines: Vec::new(),
        }
    }

    /// Creates a disabled buffer.
    pub fn disabled() -> Self {
        Self::new(false)
    }

    /// Whether collection is currently enabled.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Enables or disables collection, clearing any stale lines when disabled.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.lines.clear();
        }
    }

    /// Pushes a line, unless collection is disabled.
    pub fn push(&mut self, line: L) {
        if self.enabled {
            self.lines.push(line);
        }
    }

    /// Pushes every line from `lines`, unless collection is disabled.
    pub fn extend<I: IntoIterator<Item = L>>(&mut self, lines: I) {
        if self.enabled {
            self.lines.extend(lines);
        }
    }

    /// Removes all collected lines without changing the enabled state.
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Borrows all collected lines.
    pub fn lines(&self) -> &[L] {
        &self.lines
    }

    /// Number of collected lines.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether no lines have been collected.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(value: f32) -> DebugLine2D {
        DebugLine2D::new(
            Point2::new(value, 0.0),
            Point2::new(value, 1.0),
            [1.0, 1.0, 1.0, 1.0],
        )
    }

    #[test]
    fn enabled_buffers_collect() {
        let mut lines = DebugLines::new(true);
        lines.push(line(0.0));
        lines.extend([line(1.0), line(2.0)]);

        assert_eq!(lines.len(), 3);
        assert!(!lines.is_empty());
    }

    #[test]
    fn disabled_buffers_drop_pushes() {
        let mut lines = DebugLines::new(false);
        lines.push(line(0.0));
        lines.extend([line(1.0)]);
        assert!(lines.is_empty());
    }

    #[test]
    fn toggling_off_clears_previous_lines() {
        let mut lines = DebugLines::new(true);
        lines.push(line(0.0));

        lines.set_enabled(false);
        assert!(lines.is_empty());
        assert!(!lines.is_enabled());

        lines.set_enabled(true);
        lines.push(line(1.0));
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn clearing_keeps_collection_enabled() {
        let mut lines = DebugLines::new(true);
        lines.push(line(0.0));
        lines.clear();

        assert!(lines.is_empty());
        assert!(lines.is_enabled());
    }

    #[test]
    fn line_lengths_are_measured_in_world_units() {
        let flat = DebugLine2D::new(
            Point2::new(0.0, 0.0),
            Point2::new(3.0, 4.0),
            [0.0, 1.0, 0.0, 1.0],
        );
        assert!((flat.length() - 5.0).abs() < 1e-5);

        let spatial = DebugLine3D::new(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 3.0, 4.0),
            [0.0, 1.0, 0.0, 1.0],
        );
        assert!((spatial.length() - 5.0).abs() < 1e-5);
    }
}
