use wgpu::{FilterMode as WFilterMode, MipmapFilterMode};

/// Magnification, minification, and mipmap filtering modes for a sampler.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct FilterMode {
    /// Filter used when magnifying a texture.
    pub mag: WFilterMode,
    /// Filter used when minifying a texture.
    pub min: WFilterMode,
    /// Filter used between mip levels.
    pub mipmap: MipmapFilterMode,
}

impl FilterMode {
    /// Linear magnification, minification, and mipmap filtering.
    pub fn linear() -> Self {
        Self {
            mag: WFilterMode::Linear,
            min: WFilterMode::Linear,
            mipmap: MipmapFilterMode::Linear,
        }
    }

    /// Nearest-neighbour magnification, minification, and mipmap filtering.
    pub fn nearest() -> Self {
        Self {
            mag: WFilterMode::Nearest,
            min: WFilterMode::Nearest,
            mipmap: MipmapFilterMode::Nearest,
        }
    }
}

impl Default for FilterMode {
    fn default() -> Self {
        Self {
            mag: WFilterMode::Linear,
            min: WFilterMode::Linear,
            mipmap: MipmapFilterMode::Nearest,
        }
    }
}
