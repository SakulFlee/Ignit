//! GPU texture and buffer resource types, descriptors, and upload helpers.
//!
//! [`TextureDescriptor`] describes a texture from a file (`File`/`FileLinear`),
//! raw pixel data (`Data`), a block-compressed mip chain (`Compressed`), or
//! explicit wgpu descriptors (`Custom`). [`Texture::from_descriptor`] realizes
//! it into a [`Texture`] holding a wgpu texture, view, and sampler.
//! [`BufferDescriptor`] describes uniform/storage buffers used by shader
//! bindings, and [`build_mip_chain_8bit`] generates CPU mip chains.
//!
//! ## Block-compressed textures and DDS
//!
//! `.dds` files and [`TextureDescriptor::Compressed`] are supported for BC1,
//! BC3, BC5, and BC7 block-compressed formats (legacy DXT1/DXT5 and BC5/ATI2
//! FourCCs plus DX10 DXGI formats). Constraints:
//!
//! - 2D textures only: cube maps, volume textures, texture arrays, and
//!   multisampled textures are rejected.
//! - `width` and `height` must be multiples of the format's block dimensions
//!   (4×4 for BC1/BC3/BC7, 4×4 blocks with 8/16-byte blocks for BC5).
//! - Upload data is a tightly packed, base-first concatenation of
//!   `ceil(width / block_w) * ceil(height / block_h) * block_bytes` per level.
//!   Short payloads return [`TextureError::CompressedDataSizeMismatch`];
//!   trailing bytes are ignored with a warning. DDS mip counts are clamped to
//!   the full chain, and `Compressed` descriptors must start at mip 0 and use a
//!   valid mip count.
//! - File and compressed paths do not generate mips: the supplied chain (or a
//!   single level) is uploaded as-is.
//!
//! ## Adapter support and fallback
//!
//! BC formats require wgpu's `TEXTURE_COMPRESSION_BC` feature.
//! [`Texture::format_supported`] reports whether the device exposes the
//! format's required features. [`Texture::from_descriptor_or_fallback`] loads
//! a descriptor and, only on [`TextureError::UnsupportedFormat`], substitutes
//! a neutral 1×1 texture (white for sRGB or linear formats, a flat normal for
//! BC5 normal maps) and logs the fallback once per format. Missing files,
//! corrupt data, and invalid descriptors still return errors. Material
//! realization uses this fallback path so models still render on adapters
//! without BC support.
//!
//! ```
//! use ignit_texture::TextureDescriptor;
//!
//! let white = TextureDescriptor::uniform_rgba_white(true);
//! assert_eq!(white.view_dimension(), wgpu::TextureViewDimension::D2);
//! ```
//!
//! ```no_run
//! use ignit_texture::{Texture, TextureDescriptor};
//!
//! fn load(
//!     device: &wgpu::Device,
//!     queue: &wgpu::Queue,
//! ) -> Result<Texture, ignit_texture::TextureError> {
//!     Texture::from_descriptor(
//!         &TextureDescriptor::File {
//!             path: "Textures/albedo.png".into(),
//!             usages: wgpu::TextureUsages::TEXTURE_BINDING,
//!         },
//!         device,
//!         queue,
//!     )
//! }
//! ```
#![warn(missing_docs)]

mod buffer;
pub use buffer::*;

mod compressed;

mod dds;
pub use dds::*;

mod texture;
pub use texture::*;

mod size;
pub use size::*;

mod error;
pub use error::*;

mod mip;
pub use mip::*;

mod descriptor;
pub use descriptor::*;

mod filter_mode;
pub use filter_mode::*;
