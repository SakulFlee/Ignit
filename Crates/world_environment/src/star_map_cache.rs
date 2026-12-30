//! Disk cache for the deterministic upper-hemisphere star map.
//!
//! The star map depends only on its dimensions and `star_density`; it does not
//! change with time of day or sky palette. Generating it costs roughly 64×27
//! hash evaluations per texel, so caching the mip chain across runs avoids a
//! large first-frame hitch.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ignit_file_manager::FileManager;
use ignit_texture::Texture;
use wgpu::{
    AddressMode, Device, Extent3d, FilterMode as WFilterMode, MipmapFilterMode, Origin3d, Queue,
    SamplerDescriptor, TexelCopyBufferInfo, TexelCopyBufferLayout, TexelCopyTextureInfo,
    TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
};

use crate::{WorldEnvironmentError, poll_wait};

const STAR_MAP_MAGIC: &[u8; 4] = b"IGSM";
const STAR_MAP_VERSION: u32 = 1;
const ROW_ALIGN: u32 = 256;
const BYTES_PER_PIXEL: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_path_depends_on_size_and_density() {
        let base = cache_path(64, 16, 6, 0.06);
        assert_eq!(base, cache_path(64, 16, 6, 0.06));
        assert_ne!(base, cache_path(128, 32, 6, 0.06));
        assert_ne!(base, cache_path(64, 16, 6, 0.1));
    }
}

/// Cache-relative path for a star map keyed by its dimensions and density.
pub(crate) fn cache_path(width: u32, height: u32, mip_count: u32, star_density: f32) -> String {
    let mut hasher = DefaultHasher::new();
    STAR_MAP_VERSION.hash(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    mip_count.hash(&mut hasher);
    star_density.to_bits().hash(&mut hasher);
    format!("Ignit/SkyStarMaps/{:016x}", hasher.finish())
}

/// Creates the star-map texture and sampler layout.
pub(crate) fn create_texture(width: u32, height: u32, mip_count: u32, device: &Device) -> Texture {
    let map_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Dynamic Sky Star Map"),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::STORAGE_BINDING
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let map_view = map_texture.create_view(&TextureViewDescriptor {
        label: Some("Dynamic Sky Star Map view"),
        dimension: Some(wgpu::TextureViewDimension::D2),
        ..Default::default()
    });
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("Dynamic Sky Star Map sampler"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: WFilterMode::Linear,
        min_filter: WFilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..Default::default()
    });
    Texture::from_existing(
        map_texture,
        map_view,
        sampler,
        wgpu::TextureViewDimension::D2,
    )
}

/// Loads a cached star map from disk, validating dimensions and mip count.
pub(crate) fn load(
    path: &str,
    width: u32,
    height: u32,
    mip_count: u32,
    device: &Device,
    queue: &Queue,
) -> Option<Texture> {
    let file_manager = FileManager::global().ok()?;
    let bytes = file_manager.read_cache_bytes(path).ok()?;
    if bytes.len() < 20 || &bytes[0..4] != STAR_MAP_MAGIC {
        return None;
    }
    let read_u32 = |offset: usize| -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    };
    let version = read_u32(4);
    let cached_width = read_u32(8);
    let cached_height = read_u32(12);
    let cached_mips = read_u32(16);
    if version != STAR_MAP_VERSION
        || cached_width != width
        || cached_height != height
        || cached_mips != mip_count
    {
        return None;
    }

    let mut offset = 20usize;
    let texture = create_texture(width, height, mip_count, device);
    for mip in 0..mip_count {
        let mip_width = (width >> mip).max(1);
        let mip_height = (height >> mip).max(1);
        let row_bytes = mip_width as usize * BYTES_PER_PIXEL as usize;
        let tight_size = row_bytes * mip_height as usize;
        if offset + tight_size > bytes.len() {
            return None;
        }
        let tight = &bytes[offset..offset + tight_size];
        offset += tight_size;

        let aligned_row = row_bytes.div_ceil(ROW_ALIGN as usize) * ROW_ALIGN as usize;
        let mut padded = vec![0u8; aligned_row * mip_height as usize];
        for row in 0..mip_height as usize {
            padded[row * aligned_row..row * aligned_row + row_bytes]
                .copy_from_slice(&tight[row * row_bytes..(row + 1) * row_bytes]);
        }
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: texture.texture(),
                mip_level: mip,
                origin: Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &padded,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(aligned_row as u32),
                rows_per_image: Some(mip_height),
            },
            Extent3d {
                width: mip_width,
                height: mip_height,
                depth_or_array_layers: 1,
            },
        );
    }
    Some(texture)
}

/// Reads back the star map mip chain and writes it to the disk cache.
pub(crate) fn store(
    path: &str,
    map: &Texture,
    device: &Device,
    queue: &Queue,
) -> Result<(), WorldEnvironmentError> {
    let size = map.texture().size();
    let mip_count = map.texture().mip_level_count();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(STAR_MAP_MAGIC);
    bytes.extend_from_slice(&STAR_MAP_VERSION.to_le_bytes());
    bytes.extend_from_slice(&size.width.to_le_bytes());
    bytes.extend_from_slice(&size.height.to_le_bytes());
    bytes.extend_from_slice(&mip_count.to_le_bytes());

    for mip in 0..mip_count {
        let mip_width = (size.width >> mip).max(1);
        let mip_height = (size.height >> mip).max(1);
        let row_bytes = mip_width * BYTES_PER_PIXEL;
        let aligned_row = row_bytes.div_ceil(ROW_ALIGN) * ROW_ALIGN;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sky Star Map Cache Readback"),
            size: u64::from(aligned_row) * u64::from(mip_height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo {
                texture: map.texture(),
                mip_level: mip,
                origin: Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            TexelCopyBufferInfo {
                buffer: &buffer,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(aligned_row),
                    rows_per_image: Some(mip_height),
                },
            },
            Extent3d {
                width: mip_width,
                height: mip_height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        poll_wait(device, "Sky star map cache readback")
            .map_err(|_| WorldEnvironmentError::msg("star map readback wait failed"))?;
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        poll_wait(device, "Sky star map cache map")
            .map_err(|_| WorldEnvironmentError::msg("star map readback map wait failed"))?;
        match receiver.recv() {
            Ok(Ok(())) => {}
            _ => return Err(WorldEnvironmentError::msg("star map readback map failed")),
        }
        let data = slice
            .get_mapped_range()
            .map_err(|error| WorldEnvironmentError::msg(format!("{error:?}")))?;
        for row in 0..mip_height as usize {
            let start = row * aligned_row as usize;
            bytes.extend_from_slice(&data[start..start + row_bytes as usize]);
        }
        drop(data);
        buffer.unmap();
    }

    let file_manager = FileManager::global().map_err(WorldEnvironmentError::Fs)?;
    file_manager
        .write_cache_bytes(path, &bytes)
        .map_err(WorldEnvironmentError::Fs)
}
