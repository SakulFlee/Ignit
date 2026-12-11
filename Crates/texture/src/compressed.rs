//! Shared layout and upload helpers for block-compressed textures.
//!
//! DDS files and [`crate::TextureDescriptor::Compressed`] both describe a
//! tightly packed, base-first mip chain. These helpers keep the block rounding
//! and row-pitch rules in one place.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use wgpu::{
    Extent3d, Origin3d, Queue, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect,
    TextureFormat,
};

use crate::TextureError;

/// The upload layout of one block-compressed mip level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockLevel {
    /// Physical width: the virtual width rounded up to whole blocks.
    pub width: u32,
    /// Physical height: the virtual height rounded up to whole blocks.
    pub height: u32,
    /// Bytes in one row of blocks.
    pub bytes_per_row: u32,
    /// Number of block rows.
    pub rows: u32,
    /// Number of tightly packed bytes this level occupies.
    pub bytes: usize,
}

/// Returns `true` for formats that store 4x4 (or larger) blocks.
pub(crate) fn is_block_compressed(format: TextureFormat) -> bool {
    format.block_dimensions() != (1, 1)
}

/// Block-rounded layout of one mip level.
pub(crate) fn level_layout(format: TextureFormat, width: u32, height: u32) -> Option<BlockLevel> {
    if !is_block_compressed(format) {
        return None;
    }

    let (block_width, block_height) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None)? as usize;
    let blocks_x = width.div_ceil(block_width).max(1);
    let blocks_y = height.div_ceil(block_height).max(1);

    Some(BlockLevel {
        width: blocks_x * block_width,
        height: blocks_y * block_height,
        bytes_per_row: blocks_x * block_bytes as u32,
        rows: blocks_y,
        bytes: blocks_x as usize * blocks_y as usize * block_bytes,
    })
}

/// Number of tightly packed bytes in a `mip_levels`-long chain.
pub(crate) fn chain_len(
    format: TextureFormat,
    width: u32,
    height: u32,
    mip_levels: u32,
) -> Option<usize> {
    let mut total = 0usize;
    for level in 0..mip_levels.max(1) {
        let layout = level_layout(format, (width >> level).max(1), (height >> level).max(1))?;
        total = total.checked_add(layout.bytes)?;
    }
    Some(total)
}

/// Uploads a tightly packed, base-first block-compressed mip chain.
///
/// Each level is written with block-rounded extents, `bytes_per_row` covering
/// whole blocks, and `rows_per_image` counting block rows. Trailing bytes are
/// ignored with a warning; a short buffer is rejected instead of leaving the
/// tail of the texture undefined.
pub(crate) fn upload_compressed(
    texture: &Texture,
    data: &[u8],
    format: TextureFormat,
    width: u32,
    height: u32,
    mip_levels: u32,
    queue: &Queue,
) -> Result<(), TextureError> {
    let expected = chain_len(format, width, height, mip_levels).ok_or_else(|| {
        TextureError::InvalidDescriptor(format!(
            "{format:?} is not a block-compressed texture format"
        ))
    })?;
    if data.len() < expected {
        return Err(TextureError::CompressedDataSizeMismatch {
            expected,
            actual: data.len(),
            width,
            height,
            mip_levels,
        });
    }
    if data.len() > expected {
        log::warn!(
            "Compressed texture data surplus: expected {expected} bytes for {width}x{height} \
             over {mip_levels} mip levels, got {} bytes",
            data.len()
        );
    }

    let mut offset = 0usize;
    for level in 0..mip_levels {
        let layout = level_layout(format, (width >> level).max(1), (height >> level).max(1))
            .ok_or_else(|| {
                TextureError::InvalidDescriptor(format!(
                    "{format:?} is not a block-compressed texture format"
                ))
            })?;
        let end = offset + layout.bytes;
        queue.write_texture(
            TexelCopyTextureInfo {
                texture,
                aspect: TextureAspect::All,
                origin: Origin3d::ZERO,
                mip_level: level,
            },
            &data[offset..end],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(layout.bytes_per_row),
                rows_per_image: Some(layout.rows),
            },
            Extent3d {
                width: layout.width,
                height: layout.height,
                depth_or_array_layers: 1,
            },
        );
        offset = end;
    }

    Ok(())
}

/// Logs an unsupported texture format once per format.
pub(crate) fn warn_unsupported_once(format: TextureFormat, context: &str) {
    static REPORTED: OnceLock<Mutex<HashSet<TextureFormat>>> = OnceLock::new();
    let reported = REPORTED.get_or_init(|| Mutex::new(HashSet::new()));
    let first = reported
        .lock()
        .map(|mut formats| formats.insert(format))
        .unwrap_or(true);

    if first {
        log::warn!(
            "{context}: texture format {format:?} is not supported by this adapter; \
             using a 1x1 fallback"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_layout_rounds_extents_to_blocks() {
        // A 2x2 mip level still occupies one full 4x4 BC1 block.
        let layout = level_layout(TextureFormat::Bc1RgbaUnorm, 2, 2).expect("BC1");
        assert_eq!(layout.width, 4);
        assert_eq!(layout.height, 4);
        assert_eq!(layout.bytes_per_row, 8);
        assert_eq!(layout.rows, 1);
        assert_eq!(layout.bytes, 8);
    }

    #[test]
    fn chain_len_sums_block_rounded_levels() {
        // 8x8 BC3 = 4 blocks * 16 bytes, then 4x4 = 1 block * 16 bytes.
        assert_eq!(chain_len(TextureFormat::Bc3RgbaUnorm, 8, 8, 2), Some(80));
        // A 4x4 BC1 image can have at most three levels, each one block.
        assert_eq!(chain_len(TextureFormat::Bc1RgbaUnorm, 4, 4, 3), Some(24));
        // Non-block formats have no block chain.
        assert_eq!(chain_len(TextureFormat::Rgba8Unorm, 4, 4, 1), None);
    }

    #[test]
    fn block_compression_is_detected_from_block_dimensions() {
        assert!(is_block_compressed(TextureFormat::Bc1RgbaUnorm));
        assert!(is_block_compressed(TextureFormat::Bc7RgbaUnormSrgb));
        assert!(!is_block_compressed(TextureFormat::Rgba8Unorm));
        assert!(!is_block_compressed(TextureFormat::Depth32Float));
    }
}
