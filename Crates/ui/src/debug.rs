//! Runtime toggles and statistics for inspecting the UI itself.

/// Which UI debug overlays are painted over the regular UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiDebugSettings {
    /// Master switch.
    pub enabled: bool,
    /// Draw a border around each render batch.
    pub batches: bool,
    /// Draw a border around each scissor/clip rectangle.
    pub clips: bool,
    /// Highlight focused and hovered nodes.
    pub focus: bool,
    /// Draw a border around each shaped text run.
    pub text_quads: bool,
}

/// Text-atlas and shaping statistics sampled after the last UI update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiTextStats {
    /// Number of shaped-text cache hits.
    pub cache_hits: u64,
    /// Number of shaped-text cache misses.
    pub cache_misses: u64,
    /// Number of glyphs rasterized this update.
    pub rasterizations: u64,
    /// Number of glyph atlas cache hits.
    pub atlas_hits: u64,
    /// Number of allocated glyph atlas pages.
    pub atlas_pages: usize,
    /// Number of glyphs evicted from the atlas.
    pub evictions: u64,
}
