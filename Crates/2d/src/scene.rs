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
}

impl Scene2DBatch {
    /// Clears the batch and resets extraction statistics.
    pub fn clear(&mut self) {
        self.batch.clear();
        self.stats = Scene2DStats::default();
    }

    /// Whether the extracted batch contains no vertices.
    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }
}
