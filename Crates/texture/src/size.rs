/// Dimensions and mip range of a texture upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureSize {
    /// Base-level width in pixels.
    pub width: u32,
    /// Base-level height in pixels.
    pub height: u32,
    /// Number of array layers or depth slices (usually 1).
    pub depth_or_array_layers: u32,
    /// First mip level referenced by the texture view.
    pub base_mip: u32,
    /// Number of mip levels in the upload (at least 1).
    pub mip_levels: u32,
}

impl Default for TextureSize {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            depth_or_array_layers: 1,
            base_mip: 0,
            mip_levels: 1,
        }
    }
}
