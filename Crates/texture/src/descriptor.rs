use std::{ffi::OsString, hash::Hash};

use crate::TextureSize;
use crate::filter_mode::FilterMode;
use wgpu::{Color, Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDimension};

/// Description of a texture to load, build from data, or create with wgpu
/// descriptors.
#[derive(Debug, Clone, PartialEq)]
pub enum TextureDescriptor {
    /// Defines a path for a texture to be loaded from.
    /// ⚠️ This file has to be accessible @runtime!
    ///
    /// For supported formats check the [Image documentation](https://github.com/image-rs/image/blob/main/README.md#supported-image-formats).
    /// Files ending in `.dds` are loaded as block-compressed BC1/BC3/BC5/BC7
    /// textures instead.
    File {
        /// Asset-relative path to an image or `.dds` file.
        path: OsString,
        /// wgpu usage flags for the created texture.
        usages: TextureUsages,
    },
    /// Same as [`Self::File`], but uploads the image as a linear
    /// `Rgba8Unorm` texture.
    ///
    /// Use this for roughness, metallic, occlusion, or normal data. The
    /// regular [`Self::File`] path applies the sRGB transfer function.
    FileLinear {
        /// Asset-relative path to an image file.
        path: OsString,
        /// wgpu usage flags for the created texture.
        usages: TextureUsages,
    },
    /// Defines a texture directly from data.
    /// Assumes to be SRGBA-like data.
    ///
    /// The channels field defines how many channels are actually used.  
    /// `[TextureChannel::RGBA]` would result in Rgba8UnormSrgb.
    /// `[TextureChannel::R]` would result in R8Unorm.
    Data {
        /// Tightly packed pixel data in `format`.
        pixels: Vec<u8>,
        /// Dimensions and mip count of the texture.
        size: TextureSize,
        /// wgpu usage flags for the created texture.
        usages: TextureUsages,
        /// Pixel format of `pixels`.
        format: TextureFormat,
        /// Texture dimension (`D1`, `D2`, or `D3`).
        texture_dimension: TextureDimension,
        /// View dimension used to sample the texture.
        texture_view_dimension: TextureViewDimension,
        /// Sampler filtering mode.
        filter_mode: FilterMode,
    },
    /// In case you need a custom set of descriptors.
    Custom {
        /// Texture Descriptor.
        /// Check `wgpu::TextureDescriptor` for more information.
        texture_descriptor: wgpu::TextureDescriptor<'static>,
        /// Texture View Descriptor.
        /// Check `wgpu::TextureViewDescriptor` for more information.
        view_descriptor: wgpu::TextureViewDescriptor<'static>,
        /// Texture Sampler Descriptor.
        /// Check `wgpu::SamplerDescriptor` for more information.
        sampler_descriptor: wgpu::SamplerDescriptor<'static>,
        /// Upload extent for `data`.
        size: Extent3d,
        /// Pixel data to upload, empty for an uninitialized texture.
        data: Vec<u8>,
    },
    /// Defines a block-compressed 2D texture from tightly packed mip data.
    ///
    /// `pixels` is the concatenated mip chain, base level first. Every level is
    /// tightly packed: `ceil(width / 4) * ceil(height / 4) * block_bytes` for
    /// BC formats. `size.width` and `size.height` are the virtual (logical)
    /// extents, not the block-rounded physical extents.
    ///
    /// This is the direct counterpart to a `.dds` file. Use it when the bytes
    /// come from an asset pipeline, an importer, or a runtime encoder instead
    /// of the file system.
    Compressed {
        /// Tightly packed, base-first block-compressed mip chain.
        pixels: Vec<u8>,
        /// Logical dimensions and mip count of the compressed texture.
        size: TextureSize,
        /// Block-compressed pixel format (BC1, BC3, BC5, or BC7).
        format: TextureFormat,
        /// wgpu usage flags for the created texture.
        usages: TextureUsages,
        /// Sampler filtering mode.
        filter_mode: FilterMode,
    },
}

impl TextureDescriptor {
    /// View dimension this descriptor will produce.
    ///
    /// This is available without creating the texture, so shader bind-group
    /// layouts can be built before material texture data is realized.
    pub fn view_dimension(&self) -> TextureViewDimension {
        match self {
            Self::Data {
                texture_view_dimension,
                ..
            } => *texture_view_dimension,
            Self::File { .. } => TextureViewDimension::D2,
            Self::FileLinear { .. } => TextureViewDimension::D2,
            Self::Compressed { .. } => TextureViewDimension::D2,
            Self::Custom {
                view_descriptor, ..
            } => view_descriptor
                .dimension
                .unwrap_or(TextureViewDimension::D2),
        }
    }

    /// A 1×1 opaque white RGBA texture, sRGB-encoded when `srgb` is true.
    pub fn uniform_rgba_white(srgb: bool) -> Self {
        Self::uniform_rgba_color(
            Color {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            srgb,
        )
    }
    /// A 1×1 opaque black RGBA texture, sRGB-encoded when `srgb` is true.
    pub fn uniform_rgba_black(srgb: bool) -> Self {
        Self::uniform_rgba_color(
            Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            srgb,
        )
    }
    /// A 1×1 opaque mid-grey RGBA texture, sRGB-encoded when `srgb` is true.
    pub fn uniform_rgba_gray(srgb: bool) -> Self {
        Self::uniform_rgba_color(
            Color {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
            },
            srgb,
        )
    }

    /// A 1×1 RGBA texture filled with `color`, using an sRGB format when
    /// `srgb` is true.
    ///
    /// Alpha is normalized to opaque.
    pub fn uniform_rgba_color(color: Color, srgb: bool) -> Self {
        Self::Data {
            pixels: vec![
                ((color.r.clamp(0.0, 1.0)) * 255.0) as u8,
                ((color.g.clamp(0.0, 1.0)) * 255.0) as u8,
                ((color.b.clamp(0.0, 1.0)) * 255.0) as u8,
                255u8,
            ],
            size: TextureSize {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 1,
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: if srgb {
                TextureFormat::Rgba8UnormSrgb
            } else {
                TextureFormat::Rgba8Unorm
            },
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::default(),
        }
    }

    /// A 1×1 RGBA texture from components in `0.0..=1.0`, using an sRGB format
    /// when `srgb` is true.
    pub fn uniform_rgba_value(r: f64, g: f64, b: f64, a: f64, srgb: bool) -> Self {
        Self::uniform_rgba_color(Color { r, g, b, a }, srgb)
    }

    /// A 1×1 single-channel (`R8Unorm`) black texture.
    pub fn uniform_luma_black() -> Self {
        Self::Data {
            pixels: vec![0u8],
            size: TextureSize {
                width: 1,
                height: 1,
                ..Default::default()
            },
            format: TextureFormat::R8Unorm,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::default(),
        }
    }

    /// A 1×1 single-channel (`R8Unorm`) white texture.
    pub fn uniform_luma_white() -> Self {
        Self::Data {
            pixels: vec![255u8],
            size: TextureSize {
                width: 1,
                height: 1,
                ..Default::default()
            },
            format: TextureFormat::R8Unorm,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::default(),
        }
    }

    /// A 1×1 single-channel (`R8Unorm`) mid-grey texture.
    pub fn uniform_luma_gray() -> Self {
        Self::Data {
            pixels: vec![128u8],
            size: TextureSize {
                width: 1,
                height: 1,
                ..Default::default()
            },
            format: TextureFormat::R8Unorm,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,

            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::default(),
        }
    }

    /// A 1×1 single-channel (`R8Unorm`) texture from a value in `0.0..=1.0`.
    pub fn uniform_luma_value(value: f64) -> Self {
        Self::Data {
            pixels: vec![((value.clamp(0.0, 1.0)) * 255.0) as u8],
            size: TextureSize {
                width: 1,
                height: 1,
                ..Default::default()
            },
            format: TextureFormat::R8Unorm,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::default(),
        }
    }
}

impl Eq for TextureDescriptor {}

impl Hash for TextureDescriptor {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            TextureDescriptor::File { path, usages } => {
                path.hash(state);
                usages.hash(state);
            }
            TextureDescriptor::FileLinear { path, usages } => {
                path.hash(state);
                usages.hash(state);
            }
            TextureDescriptor::Data {
                pixels,
                size,
                format,
                usages,
                texture_dimension,
                texture_view_dimension,
                filter_mode,
            } => {
                pixels.hash(state);
                size.hash(state);
                format.hash(state);
                usages.hash(state);
                texture_dimension.hash(state);
                texture_view_dimension.hash(state);
                filter_mode.hash(state);
            }
            TextureDescriptor::Custom {
                texture_descriptor,
                view_descriptor,
                sampler_descriptor,
                size,
                data,
            } => {
                texture_descriptor.hash(state);

                view_descriptor.label.hash(state);
                view_descriptor.format.hash(state);
                view_descriptor.dimension.hash(state);
                view_descriptor.aspect.hash(state);
                view_descriptor.base_mip_level.hash(state);
                view_descriptor.mip_level_count.hash(state);
                view_descriptor.base_array_layer.hash(state);
                view_descriptor.array_layer_count.hash(state);

                sampler_descriptor.label.hash(state);
                sampler_descriptor.address_mode_u.hash(state);
                sampler_descriptor.address_mode_v.hash(state);
                sampler_descriptor.address_mode_w.hash(state);
                sampler_descriptor.mag_filter.hash(state);
                sampler_descriptor.min_filter.hash(state);
                sampler_descriptor.mipmap_filter.hash(state);
                sampler_descriptor.lod_min_clamp.to_le_bytes().hash(state);
                sampler_descriptor.lod_max_clamp.to_le_bytes().hash(state);
                sampler_descriptor.compare.hash(state);
                sampler_descriptor.anisotropy_clamp.hash(state);
                sampler_descriptor.border_color.hash(state);

                data.hash(state);
                size.hash(state);
            }
            TextureDescriptor::Compressed {
                pixels,
                size,
                format,
                usages,
                filter_mode,
            } => {
                pixels.hash(state);
                size.hash(state);
                format.hash(state);
                usages.hash(state);
                filter_mode.hash(state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_descriptor_reports_its_view_dimension() {
        let descriptor = TextureDescriptor::Data {
            pixels: Vec::new(),
            size: TextureSize::default(),
            usages: TextureUsages::empty(),
            format: TextureFormat::Rgba8Unorm,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::Cube,
            filter_mode: FilterMode::nearest(),
        };

        assert_eq!(descriptor.view_dimension(), TextureViewDimension::Cube);
    }

    #[test]
    fn file_descriptor_defaults_to_2d() {
        let descriptor = TextureDescriptor::File {
            path: OsString::from("test.png"),
            usages: TextureUsages::TEXTURE_BINDING,
        };

        assert_eq!(descriptor.view_dimension(), TextureViewDimension::D2);
    }

    #[test]
    fn linear_file_descriptor_defaults_to_2d() {
        let descriptor = TextureDescriptor::FileLinear {
            path: OsString::from("test.png"),
            usages: TextureUsages::TEXTURE_BINDING,
        };

        assert_eq!(descriptor.view_dimension(), TextureViewDimension::D2);
    }

    #[test]
    fn compressed_descriptor_defaults_to_2d() {
        let descriptor = TextureDescriptor::Compressed {
            pixels: Vec::new(),
            size: TextureSize::default(),
            format: TextureFormat::Bc1RgbaUnormSrgb,
            usages: TextureUsages::TEXTURE_BINDING,
            filter_mode: FilterMode::nearest(),
        };

        assert_eq!(descriptor.view_dimension(), TextureViewDimension::D2);
    }
}
