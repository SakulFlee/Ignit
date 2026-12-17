use std::fmt::{Display, Formatter, Result as FmtResult};

use wgpu::TextureFormat;

/// Errors returned while loading, validating, or realizing textures.
#[derive(Debug)]
pub enum TextureError {
    /// Decoding an image file failed.
    ImageError(image::ImageError),
    /// Reading or opening image data failed.
    IOError(std::io::Error),
    /// The file manager backend failed to read an asset.
    FsError(ignit_file_manager::FsError),
    /// A DDS file could not be parsed, or used an unsupported layout.
    Dds(String),
    /// The adapter does not support the required compressed format.
    UnsupportedFormat(TextureFormat),
    /// A compressed descriptor asked for a layout the block uploader cannot
    /// represent, for example a cube map or a non-block format.
    InvalidDescriptor(String),
    /// The compressed pixel data is smaller than the block-rounded mip chain
    /// requires. Writing it would leave the tail of the texture undefined.
    CompressedDataSizeMismatch {
        /// Minimum number of bytes required for the block-rounded mip chain.
        expected: usize,
        /// Number of bytes supplied.
        actual: usize,
        /// Virtual base-level width in pixels.
        width: u32,
        /// Virtual base-level height in pixels.
        height: u32,
        /// Number of mip levels in the supplied chain.
        mip_levels: u32,
    },
    /// The supplied pixel data is smaller than the `width x height x
    /// depth_or_array_layers` extent requires. Writing it would leave the tail
    /// of the texture undefined, so this is rejected instead of uploaded.
    DataSizeMismatch {
        /// Minimum number of bytes required for the extent.
        expected: usize,
        /// Number of bytes supplied.
        actual: usize,
        /// Texture width in pixels.
        width: u32,
        /// Texture height in pixels.
        height: u32,
        /// Number of array layers or depth slices.
        depth_or_array_layers: u32,
        /// Bytes per pixel for the target format.
        bytes_per_pixel: u32,
    },
    /// A GPU texture readback failed, timed out, or could not be mapped.
    Readback(String),
}

impl Display for TextureError {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self {
            Self::ImageError(e) => write!(f, "Image error: {e}"),
            Self::IOError(e) => write!(f, "IO error: {e}"),
            Self::FsError(e) => write!(f, "File system error: {e}"),
            Self::Dds(message) => write!(f, "DDS error: {message}"),
            Self::UnsupportedFormat(format) => {
                let required = format.required_features();
                write!(
                    f,
                    "Adapter does not support texture format {format:?} \
                     (requires {required:?})"
                )
            }
            Self::InvalidDescriptor(message) => {
                write!(f, "Invalid texture descriptor: {message}")
            }
            Self::CompressedDataSizeMismatch {
                expected,
                actual,
                width,
                height,
                mip_levels,
            } => write!(
                f,
                "Compressed texture data size mismatch: expected at least {expected} bytes \
                 ({width}x{height} over {mip_levels} mip levels), got {actual} bytes"
            ),
            Self::DataSizeMismatch {
                expected,
                actual,
                width,
                height,
                depth_or_array_layers,
                bytes_per_pixel,
            } => write!(
                f,
                "Texture data size mismatch: expected at least {expected} bytes \
                 ({width}x{height}x{depth_or_array_layers} @ {bytes_per_pixel} bytes/pixel), \
                 got {actual} bytes"
            ),
            Self::Readback(message) => write!(f, "Texture readback error: {message}"),
        }
    }
}

impl std::error::Error for TextureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ImageError(e) => Some(e),
            Self::IOError(e) => Some(e),
            Self::FsError(e) => Some(e),
            Self::Dds(_)
            | Self::UnsupportedFormat(_)
            | Self::InvalidDescriptor(_)
            | Self::CompressedDataSizeMismatch { .. }
            | Self::DataSizeMismatch { .. }
            | Self::Readback(_) => None,
        }
    }
}
