//! Runtime toggles and statistics for inspecting the UI itself.

/// Which UI debug overlays are painted over the regular UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiDebugSettings {
    /// Master switch.
    pub enabled: bool,
    /// Draw a border around each render batch.
    pub batches: bool,
    /// Draw a border around each scissor/clip rectangle.
    pub clips: bool,
    /// Highlight focused and hovered nodes.
    pub focus: bool,
    /// Outline each shaped text quad.
    pub text_quads: bool,
}

impl Default for UiDebugSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            batches: true,
            clips: false,
            focus: true,
            text_quads: false,
        }
    }
}

/// Text-atlas and shaping statistics sampled after the last UI update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiTextStats {
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub rasterizations: u64,
    pub atlas_hits: u64,
    pub atlas_pages: usize,
    pub evictions: u64,
}
