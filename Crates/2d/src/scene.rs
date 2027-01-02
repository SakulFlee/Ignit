//! Per-frame extracted 2D scene batch and statistics.

use crate::Batch2D;

/// Counters for one 2D scene extraction pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scene2DStats {
    /// Number of visible shapes that were extracted.
    pub shapes: usize,
    /// Number of vertices produced.
    pub vertices: usize,
    /// Number of draw calls in the batch.
    pub draw_calls: usize,
    /// Number of visible shapes skipped by camera or clip culling.
    pub culled: usize,
}

/// The extracted 2D scene geometry for the current frame.
///
/// Scene extraction clears and refills this resource every frame. Keep the
/// extraction and rendering split so the renderer only consumes a plain batch.
#[derive(Debug, Clone, Default)]
pub struct Scene2DBatch {
    /// Extracted vertex batch with per-clip draw calls.
    pub batch: Batch2D,
    /// Extraction counters for the current frame.
    pub stats: Scene2DStats,
    /// Optional linear RGBA viewport background drawn before shapes.
    pub background: Option<[f32; 4]>,
}

impl Scene2DBatch {
    /// Clears the batch and resets extraction statistics.
    pub fn clear(&mut self) {
        self.batch.clear();
        self.stats = Scene2DStats::default();
    }

    /// Sets or clears the viewport background color without clearing shapes.
    pub fn set_background(&mut self, background: Option<[f32; 4]>) {
        self.background = background;
    }

    /// Whether the extracted batch contains no vertices.
    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }

    /// Whether there is nothing to draw for this batch.
    pub fn is_render_empty(&self) -> bool {
        self.batch.is_empty() && self.background.is_none()
    }
}

/// Inset placement for a 2D scene inside the base scene viewport.
///
/// Fractions are `[x, y, width, height]` relative to the base viewport or
/// surface. The default fills the base viewport; set this resource to render a
/// nested 2D layer as a corner inset while the 3D scene keeps the full view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene2DViewport {
    /// Normalized `[x, y, width, height]` within the base viewport.
    pub rect: [f32; 4],
}

impl Default for Scene2DViewport {
    fn default() -> Self {
        Self {
            rect: [0.0, 0.0, 1.0, 1.0],
        }
    }
}

impl Scene2DViewport {
    /// Creates a viewport from normalized `[x, y, width, height]` fractions.
    pub fn from_normalized(rect: [f32; 4]) -> Self {
        Self { rect }
    }

    /// Whether this viewport covers the full base surface.
    pub fn is_full(&self) -> bool {
        self.rect[0].abs() <= 1.0e-4
            && self.rect[1].abs() <= 1.0e-4
            && (self.rect[2] - 1.0).abs() <= 1.0e-4
            && (self.rect[3] - 1.0).abs() <= 1.0e-4
    }

    /// Places an inset viewport in the bottom-right corner of a base viewport.
    ///
    /// `base_aspect` and `scene_aspect` are width / height ratios. The inset
    /// keeps the supplied scene aspect, uses `height_fraction` of the base
    /// height (shrinking further when it would exceed 45% of the base width),
    /// and leaves `margin` normalized space on both edges.
    pub fn bottom_right(
        base_aspect: f32,
        scene_aspect: f32,
        height_fraction: f32,
        margin: f32,
    ) -> Self {
        let base_aspect = base_aspect.max(0.01);
        let scene_aspect = scene_aspect.max(0.01);
        let margin = margin.clamp(0.0, 0.2);
        let mut height = height_fraction.clamp(0.05, 0.9);
        let mut width = height * scene_aspect / base_aspect;
        let max_width = 0.45;
        if width > max_width {
            width = max_width;
            height = width * base_aspect / scene_aspect;
        }
        Self {
            rect: [1.0 - margin - width, 1.0 - margin - height, width, height],
        }
    }

    /// Resolves the normalized rectangle into `base = [x, y, width, height]`.
    pub fn resolve(&self, base: [f32; 4]) -> [f32; 4] {
        let [bx, by, bw, bh] = base;
        let [x, y, width, height] = self.rect;
        [
            bx + x.clamp(0.0, 1.0) * bw,
            by + y.clamp(0.0, 1.0) * bh,
            width.clamp(0.01, 1.0) * bw,
            height.clamp(0.01, 1.0) * bh,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_right_inset_stays_in_the_corner_and_keeps_aspect() {
        let viewport = Scene2DViewport::bottom_right(16.0 / 9.0, 16.0 / 9.0, 0.32, 0.02);
        assert!(!viewport.is_full());
        let [x, y, width, height] = viewport.resolve([0.0, 0.0, 1920.0, 1080.0]);
        assert!(x > 900.0 && y > 500.0);
        assert!((x + width - (1920.0 * 0.98)).abs() < 0.01);
        assert!((y + height - (1080.0 * 0.98)).abs() < 0.01);
        assert!((width / height - 16.0 / 9.0).abs() < 1e-4);
    }

    #[test]
    fn bottom_right_inset_shrinks_when_the_scene_is_wide() {
        let viewport = Scene2DViewport::bottom_right(1.0, 4.0, 0.5, 0.02);
        let [_, _, width, height] = viewport.resolve([0.0, 0.0, 1000.0, 1000.0]);
        assert!(width <= 1000.0 * 0.45 + 1e-4);
        assert!((width / height - 4.0).abs() < 1e-4);
    }
}
