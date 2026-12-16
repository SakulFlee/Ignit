use std::cmp::Ordering;
use std::ffi::OsString;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cgmath::{Vector2, Vector4};
use ignit_file_manager::FileManager;
use image::ImageReader;
use wgpu::wgt::PollType;
use wgpu::{
    AddressMode, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, Device, Extent3d,
    FilterMode as WFilterMode, MipmapFilterMode, Origin3d, Queue, Sampler, SamplerDescriptor,
    TexelCopyBufferInfo, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture as WTexture,
    TextureAspect, TextureDescriptor as WTextureDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
};

use crate::compressed::{is_block_compressed, upload_compressed, warn_unsupported_once};
use crate::dds::parse_dds;
use crate::{FilterMode, TextureDescriptor, TextureError, TextureSize};

/// Maximum total time to spend polling for GPU work completion.
const GPU_POLL_TIMEOUT: Duration = Duration::from_secs(120);
/// Sleep duration between non-blocking poll checks.
const GPU_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// Wait for all submitted GPU work to complete, without using
/// `device.poll(Wait)` which can **panic** inside wgpu on device loss.
///
/// Uses `device.poll(Poll)` in a tight loop with `thread::sleep`, wrapped
/// in `catch_unwind` to safely handle any panics from wgpu.
fn poll_wait_texture(device: &Device, label: &str) -> Result<(), TextureError> {
    let start = std::time::Instant::now();
    loop {
        if start.elapsed() > GPU_POLL_TIMEOUT {
            return Err(TextureError::Readback(format!(
                "{label} timed out after {}s",
                GPU_POLL_TIMEOUT.as_secs()
            )));
        }

        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device.poll(PollType::Poll)))
        {
            Ok(Ok(wgpu::PollStatus::QueueEmpty | wgpu::PollStatus::WaitSucceeded)) => return Ok(()),
            Ok(Ok(wgpu::PollStatus::Poll)) => {
                std::thread::sleep(GPU_POLL_INTERVAL);
            }
            Ok(Err(error)) => {
                return Err(TextureError::Readback(format!(
                    "{label} poll error: {error:?}"
                )));
            }
            Err(panic_payload) => {
                let message = panic_payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| panic_payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("unknown panic");
                return Err(TextureError::Readback(format!(
                    "{label} poll panicked: {message}"
                )));
            }
        }
    }
}

/// A realized GPU texture with its view, sampler, and view dimension.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Texture {
    texture: WTexture,
    view: TextureView,
    sampler: Sampler,
    view_dimension: TextureViewDimension,
}

/// Outcome of comparing a pixel buffer against the extent a `write_texture`
/// call covers.
#[derive(Debug, PartialEq, Eq)]
enum DataSizeCheck {
    /// The buffer matches the extent exactly.
    Exact,
    /// The buffer holds fewer bytes than the extent needs. Uploading it would
    /// leave the tail of the texture undefined, so it is rejected.
    Undersized { required: usize },
    /// The buffer holds more than one layer needs. Legitimate, because callers
    /// such as the cube-map IBL descriptors upload a whole mip chain.
    Surplus { required: usize },
    /// The required size is not representable as a `usize`, so the buffer
    /// cannot be meaningfully validated.
    Unvalidatable,
}

/// Compares the length of a pixel buffer against the number of bytes needed to
/// cover mip level 0 of the given extent.
///
/// `write_texture` does not require 256-byte row alignment (unlike
/// `copy_buffer_to_texture`), and it spans every array layer of the extent, so
/// the requirement is exactly `width * bytes_per_pixel * height *
/// depth_or_array_layers`. Computed in `usize` with `checked_mul` because the
/// `u32` extents overflow for large textures.
fn classify_data_size(
    width: u32,
    height: u32,
    depth_or_array_layers: u32,
    bytes_per_pixel: u32,
    actual: usize,
) -> DataSizeCheck {
    let Some(required) = (width as usize)
        .checked_mul(bytes_per_pixel as usize)
        .and_then(|bytes_per_row| bytes_per_row.checked_mul(height as usize))
        .and_then(|layer| layer.checked_mul(depth_or_array_layers as usize))
    else {
        return DataSizeCheck::Unvalidatable;
    };

    match actual.cmp(&required) {
        Ordering::Less => DataSizeCheck::Undersized { required },
        Ordering::Greater => DataSizeCheck::Surplus { required },
        Ordering::Equal => DataSizeCheck::Exact,
    }
}

/// Number of bytes a compact, row-packed mip chain occupies.
///
/// Every level halves the extents, clamping at one, and covers all array
/// layers. Returns `None` when the extents overflow `usize`.
fn mip_chain_byte_len(
    width: u32,
    height: u32,
    depth_or_array_layers: u32,
    mip_levels: u32,
    bytes_per_pixel: u32,
) -> Option<usize> {
    let mut total = 0usize;
    for level in 0..mip_levels.max(1) {
        let level_width = (width >> level).max(1);
        let level_height = (height >> level).max(1);
        let level_bytes = level_width
            .checked_mul(level_height)?
            .checked_mul(depth_or_array_layers)?
            .checked_mul(bytes_per_pixel)?;
        total = total.checked_add(level_bytes as usize)?;
    }

    Some(total)
}

/// Uploads a compact mip chain, one `write_texture` per level.
fn write_mip_chain(
    texture: &WTexture,
    pixels: &[u8],
    size: &TextureSize,
    bytes_per_pixel: u32,
    queue: &Queue,
) {
    let mut offset = 0usize;
    for level in 0..size.mip_levels {
        let width = (size.width >> level).max(1);
        let height = (size.height >> level).max(1);
        let level_bytes = width as usize
            * height as usize
            * size.depth_or_array_layers as usize
            * bytes_per_pixel as usize;

        queue.write_texture(
            TexelCopyTextureInfo {
                texture,
                aspect: TextureAspect::All,
                origin: Origin3d::ZERO,
                mip_level: level,
            },
            &pixels[offset..offset + level_bytes],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * bytes_per_pixel),
                rows_per_image: Some(height),
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: size.depth_or_array_layers,
            },
        );

        offset += level_bytes;
    }
}

/// Rejects a pixel buffer that is too small for the extent it is uploaded to.
///
/// Surplus data is only warned about: uploading a whole mip chain, as the
/// cube-map IBL descriptors do, legitimately carries more than a single layer.
fn validate_data_size(
    width: u32,
    height: u32,
    depth_or_array_layers: u32,
    bytes_per_pixel: u32,
    format: TextureFormat,
    actual: usize,
) -> Result<(), TextureError> {
    match classify_data_size(
        width,
        height,
        depth_or_array_layers,
        bytes_per_pixel,
        actual,
    ) {
        DataSizeCheck::Undersized { required } => Err(TextureError::DataSizeMismatch {
            expected: required,
            actual,
            width,
            height,
            depth_or_array_layers,
            bytes_per_pixel,
        }),
        DataSizeCheck::Surplus { required } => {
            log::warn!(
                "Texture data surplus: expected {} bytes ({}x{}x{} @ {} bytes/pixel), \
                 got {} bytes. Format: {:?}",
                required,
                width,
                height,
                depth_or_array_layers,
                bytes_per_pixel,
                actual,
                format
            );
            Ok(())
        }
        DataSizeCheck::Exact | DataSizeCheck::Unvalidatable => Ok(()),
    }
}

/// Validates the descriptor fields the compressed uploader can represent.
fn validate_compressed_size(size: &TextureSize, format: TextureFormat) -> Result<(), TextureError> {
    if !is_block_compressed(format) {
        return Err(TextureError::InvalidDescriptor(format!(
            "{format:?} is not a block-compressed format"
        )));
    }
    if size.width == 0 || size.height == 0 {
        return Err(TextureError::InvalidDescriptor(
            "compressed texture has a zero extent".to_string(),
        ));
    }

    let (block_width, block_height) = format.block_dimensions();
    if !size.width.is_multiple_of(block_width) || !size.height.is_multiple_of(block_height) {
        return Err(TextureError::InvalidDescriptor(format!(
            "compressed texture extents {}x{} must be multiples of the {format:?} block size \
             {block_width}x{block_height}",
            size.width, size.height
        )));
    }

    if size.depth_or_array_layers != 1 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures support a single layer".to_string(),
        ));
    }
    if size.base_mip != 0 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures must start at mip 0".to_string(),
        ));
    }
    if size.mip_levels == 0 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures need at least one mip level".to_string(),
        ));
    }

    let max_levels = crate::mip::mip_level_count(size.width, size.height);
    if size.mip_levels > max_levels {
        return Err(TextureError::InvalidDescriptor(format!(
            "compressed texture has {} mip levels but {}x{} supports at most {max_levels}",
            size.mip_levels, size.width, size.height
        )));
    }

    Ok(())
}

/// Validates a custom descriptor that uses a block-compressed format.
fn validate_custom_compressed(
    texture_descriptor: &WTextureDescriptor,
    view_descriptor: &TextureViewDescriptor,
    data_extent: Option<Extent3d>,
) -> Result<(), TextureError> {
    if texture_descriptor.dimension != TextureDimension::D2 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures must be 2D".to_string(),
        ));
    }
    if texture_descriptor.sample_count != 1 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures cannot be multisampled".to_string(),
        ));
    }
    if texture_descriptor.size.depth_or_array_layers != 1 {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures support a single layer".to_string(),
        ));
    }

    let (block_width, block_height) = texture_descriptor.format.block_dimensions();
    if !texture_descriptor.size.width.is_multiple_of(block_width)
        || !texture_descriptor.size.height.is_multiple_of(block_height)
    {
        return Err(TextureError::InvalidDescriptor(format!(
            "compressed texture extents {}x{} must be multiples of the {:?} block size \
             {block_width}x{block_height}",
            texture_descriptor.size.width,
            texture_descriptor.size.height,
            texture_descriptor.format
        )));
    }

    if !matches!(
        view_descriptor.dimension,
        None | Some(TextureViewDimension::D2)
    ) {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures need a 2D view".to_string(),
        ));
    }
    if view_descriptor
        .array_layer_count
        .is_some_and(|layers| layers != 1)
    {
        return Err(TextureError::InvalidDescriptor(
            "compressed textures support a single layer".to_string(),
        ));
    }

    let max_levels = crate::mip::mip_level_count(
        texture_descriptor.size.width,
        texture_descriptor.size.height,
    );
    if texture_descriptor.mip_level_count == 0 || texture_descriptor.mip_level_count > max_levels {
        return Err(TextureError::InvalidDescriptor(format!(
            "compressed texture has {} mip levels but {}x{} supports at most {max_levels}",
            texture_descriptor.mip_level_count,
            texture_descriptor.size.width,
            texture_descriptor.size.height
        )));
    }

    if let Some(extent) = data_extent
        && (extent.depth_or_array_layers != 1
            || extent.width != texture_descriptor.size.width
            || extent.height != texture_descriptor.size.height)
    {
        return Err(TextureError::InvalidDescriptor(
            "compressed custom textures must upload the full 2D extent".to_string(),
        ));
    }

    Ok(())
}

impl Texture {
    /// Realizes a [`TextureDescriptor`].
    ///
    /// `File` loads PNG/JPEG/etc. as sRGB or routes `.dds` files through the
    /// block-compressed loader; `FileLinear` loads linear RGBA data;
    /// `Data` uploads pixels with validation; `Compressed` uploads a packed
    /// block-compressed mip chain; and `Custom` creates the texture from
    /// explicit wgpu descriptors.
    pub fn from_descriptor(
        descriptor: &TextureDescriptor,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        match descriptor {
            TextureDescriptor::File { path, usages } => {
                if Path::new(path)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("dds"))
                {
                    Self::from_dds_path(path, *usages, device, queue)
                } else {
                    Self::from_path_srgb(path, *usages, device, queue)
                }
            }
            TextureDescriptor::FileLinear { path, usages } => {
                Self::from_path(path, *usages, TextureFormat::Rgba8Unorm, device, queue)
            }
            TextureDescriptor::Data {
                pixels,
                size,
                format,
                usages,

                texture_dimension,
                texture_view_dimension,
                filter_mode,
            } => Self::from_data(
                pixels,
                size,
                *usages,
                *format,
                *texture_dimension,
                *texture_view_dimension,
                *filter_mode,
                device,
                queue,
            ),
            TextureDescriptor::Compressed {
                pixels,
                size,
                format,
                usages,
                filter_mode,
            } => {
                Self::from_compressed(pixels, *size, *format, *usages, *filter_mode, device, queue)
            }
            TextureDescriptor::Custom {
                texture_descriptor,
                view_descriptor,
                sampler_descriptor,
                size,
                data,
            } => Self::from_descriptors_and_data(
                texture_descriptor,
                view_descriptor,
                sampler_descriptor,
                Some((data, *size)),
                device,
                queue,
            ),
        }
    }

    /// Returns `true` when `device` can create and sample `format`.
    pub fn format_supported(device: &Device, format: TextureFormat) -> bool {
        let required = format.required_features();
        required.is_empty() || device.features().contains(required)
    }

    /// Loads a descriptor, substituting a neutral 1x1 texture when the adapter
    /// does not support the requested format.
    ///
    /// Only [`TextureError::UnsupportedFormat`] is handled here. Missing files,
    /// corrupt DDS payloads, and invalid descriptors still return an error, so
    /// asset bugs stay visible. Material realization uses this path so a DDS
    /// texture on an adapter without BC support does not drop the model.
    pub fn from_descriptor_or_fallback(
        descriptor: &TextureDescriptor,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        match Self::from_descriptor(descriptor, device, queue) {
            Err(TextureError::UnsupportedFormat(format)) => {
                let context = match descriptor {
                    TextureDescriptor::File { path, .. } => path.to_string_lossy().into_owned(),
                    TextureDescriptor::FileLinear { path, .. } => {
                        path.to_string_lossy().into_owned()
                    }
                    TextureDescriptor::Compressed { .. } => "Compressed texture".to_string(),
                    TextureDescriptor::Data { .. } => "Texture data".to_string(),
                    TextureDescriptor::Custom {
                        texture_descriptor, ..
                    } => texture_descriptor
                        .label
                        .map(str::to_owned)
                        .unwrap_or_else(|| "Custom texture".to_string()),
                };
                warn_unsupported_once(format, &context);
                Self::fallback_for(format, device, queue)
            }
            result => result,
        }
    }

    /// A neutral 1x1 texture used when an adapter cannot sample `format`.
    ///
    /// sRGB colour formats fall back to opaque white, BC5 normal maps to a flat
    /// normal, and other linear formats to opaque white.
    pub fn fallback_for(
        format: TextureFormat,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        let descriptor = if matches!(
            format,
            TextureFormat::Bc5RgUnorm | TextureFormat::Bc5RgSnorm
        ) {
            TextureDescriptor::uniform_rgba_value(0.5, 0.5, 1.0, 1.0, false)
        } else if format.has_srgb_suffix() {
            TextureDescriptor::uniform_rgba_white(true)
        } else {
            TextureDescriptor::uniform_rgba_white(false)
        };

        Self::from_descriptor(&descriptor, device, queue)
    }

    /// Creates an uninitialized 2D texture with six cube-map layers and a cube
    /// view and sampler.
    pub fn create_empty_cube_texture(
        label: Option<&str>,
        size: Vector2<u32>,
        format: TextureFormat,
        usage: TextureUsages,
        mip_levels: u32,
        device: &Device,
    ) -> Texture {
        let size = Extent3d {
            width: size.x,
            height: size.y,
            // A cube has 6 sides, so we need 6 layers
            depth_or_array_layers: 6,
        };
        let texture = device.create_texture(&WTextureDescriptor {
            label,
            size,
            mip_level_count: mip_levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::Cube),
        });

        let view = texture.create_view(&TextureViewDescriptor {
            label,
            dimension: Some(TextureViewDimension::Cube),
            array_layer_count: Some(6),
            ..Default::default()
        });

        let sampler = device.create_sampler(&SamplerDescriptor {
            label,
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: WFilterMode::Linear,
            min_filter: WFilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..Default::default()
        });

        Texture::from_existing(texture, view, sampler, TextureViewDimension::Cube)
    }

    /// Uploads a cube-map environment (six layers per mip, `Rgba16Float`
    /// layout) from pre-aligned binary data.
    #[allow(clippy::too_many_arguments)]
    pub fn from_binary_data(
        data: &[u8],
        label: Option<&str>,
        size: Vector2<u32>,
        format: TextureFormat,
        usage: TextureUsages,
        mip_levels: u32,
        device: &Device,
        queue: &Queue,
    ) -> Self {
        const ALIGN: u64 = 256;
        const BYTES_PER_PIXEL: u64 = 8; // Rgba16Float format

        let texture = Self::create_empty_cube_texture(
            label,
            size,
            format,
            usage | TextureUsages::COPY_DST,
            mip_levels,
            device,
        );

        let mut data_offset = 0;
        for mip_level in 0..mip_levels {
            let mip_size = Extent3d {
                width: size.x >> mip_level,
                height: size.y >> mip_level,
                depth_or_array_layers: 6,
            };

            let bytes_per_row = BYTES_PER_PIXEL * (mip_size.width as u64);
            let aligned_bytes_per_row = bytes_per_row.div_ceil(ALIGN) * ALIGN;

            let rows_per_layer = mip_size.height as u64;
            let bytes_per_layer = aligned_bytes_per_row * rows_per_layer;

            for layer_start in (0..mip_size.depth_or_array_layers).step_by(1) {
                let chunk_size = bytes_per_layer as usize;

                queue.write_texture(
                    TexelCopyTextureInfo {
                        texture: texture.texture(),
                        mip_level,
                        origin: Origin3d {
                            x: 0,
                            y: 0,
                            z: layer_start,
                        },
                        aspect: TextureAspect::All,
                    },
                    &data[data_offset..data_offset + chunk_size],
                    TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(aligned_bytes_per_row as u32),
                        rows_per_image: Some(mip_size.height),
                    },
                    Extent3d {
                        width: mip_size.width,
                        height: mip_size.height,
                        depth_or_array_layers: 1,
                    },
                );

                data_offset += chunk_size;
            }
        }

        texture
    }

    /// Loads an image file from the asset file manager and uploads it with the
    /// requested [`TextureFormat`].
    pub fn from_path(
        file_path: &OsString,
        usages: TextureUsages,
        format: TextureFormat,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        let path = file_path.to_string_lossy();

        let file_manager = FileManager::global().map_err(TextureError::FsError)?;
        let bytes = file_manager
            .read_asset_bytes(&path)
            .map_err(TextureError::FsError)?;

        let img = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(TextureError::IOError)?
            .decode()
            .map_err(TextureError::ImageError)?;

        let data: Vec<u8> = img.to_rgba8().into_raw();

        Self::from_descriptor(
            &TextureDescriptor::Data {
                pixels: data,
                size: TextureSize {
                    width: img.width(),
                    height: img.height(),
                    ..Default::default()
                },
                format,
                usages,

                texture_dimension: TextureDimension::D2,
                texture_view_dimension: TextureViewDimension::D2,
                filter_mode: FilterMode::default(),
            },
            device,
            queue,
        )
    }

    /// Loads an image file as an sRGB `Rgba8UnormSrgb` texture.
    pub fn from_path_srgb(
        file_path: &OsString,
        usages: TextureUsages,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        Self::from_path(
            file_path,
            usages,
            TextureFormat::Rgba8UnormSrgb,
            device,
            queue,
        )
    }

    /// Loads a block-compressed `.dds` file into a 2D texture.
    ///
    /// Only BC1, BC3, BC5, and BC7 are accepted. The file's own mip chain is
    /// uploaded as-is; DDS files without mips produce a single-level texture.
    /// Legacy DXT1/DXT5 files are treated as sRGB; DX10 files use their explicit
    /// sRGB or linear variant, and BC5 stays linear because it normally stores
    /// normals.
    pub fn from_dds_path(
        file_path: &OsString,
        usages: TextureUsages,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        let path = file_path.to_string_lossy();

        let file_manager = FileManager::global().map_err(TextureError::FsError)?;
        let bytes = file_manager
            .read_asset_bytes(&path)
            .map_err(TextureError::FsError)?;

        Self::from_dds_bytes(&bytes, usages, device, queue)
    }

    /// Loads an in-memory DDS file into a block-compressed 2D texture.
    ///
    /// This is the byte-oriented counterpart to [`Self::from_dds_path`], useful
    /// for embedded assets and tests.
    pub fn from_dds_bytes(
        bytes: &[u8],
        usages: TextureUsages,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        let image = parse_dds(bytes)?;

        Self::from_compressed(
            &image.data,
            TextureSize {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: image.mip_levels,
            },
            image.format,
            usages,
            FilterMode::linear(),
            device,
            queue,
        )
    }

    /// Creates a block-compressed 2D texture from a tightly packed mip chain.
    ///
    /// `pixels` is the concatenated chain, base level first. Levels use the
    /// block-rounded row pitch described by the compressed-texture helpers. The format
    /// must be block-compressed, and the adapter must expose the format's
    /// required features; otherwise this returns
    /// [`TextureError::UnsupportedFormat`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_compressed(
        pixels: &[u8],
        size: TextureSize,
        format: TextureFormat,
        usages: TextureUsages,
        filter_mode: FilterMode,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        validate_compressed_size(&size, format)?;
        if !Self::format_supported(device, format) {
            return Err(TextureError::UnsupportedFormat(format));
        }

        let texture = device.create_texture(&WTextureDescriptor {
            label: Some("Compressed Texture"),
            size: Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: size.mip_levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: usages | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&TextureViewDescriptor::default());
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Compressed Texture"),
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            mag_filter: filter_mode.mag,
            min_filter: filter_mode.min,
            mipmap_filter: filter_mode.mipmap,
            lod_min_clamp: 0.0,
            lod_max_clamp: 100.0,
            ..Default::default()
        });

        let texture = Self::from_existing(texture, view, sampler, TextureViewDimension::D2);
        upload_compressed(
            texture.texture(),
            pixels,
            format,
            size.width,
            size.height,
            size.mip_levels,
            queue,
        )?;

        Ok(texture)
    }

    /// In case you want a uniform, one color, image.
    /// This results in an 1-by-1 px, i.e. 4 bytes image.
    ///
    /// ⚠️ This can be used as an empty texture as there is as minimal
    /// ⚠️ as possible data usage and this resource may not even arrive
    /// ⚠️ in the shader _if_ it is not used.
    pub fn uniform_color(
        color: Vector4<u8>,
        usages: TextureUsages,
        format: TextureFormat,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        Self::from_data(
            &[color.x, color.y, color.z, color.w],
            &TextureSize {
                width: 1,
                height: 1,
                ..Default::default()
            },
            usages,
            format,
            TextureDimension::D2,
            TextureViewDimension::D2,
            FilterMode::default(),
            device,
            queue,
        )
    }

    /// Creates a texture from raw pixel data and uploads it.
    ///
    /// Block-compressed formats are routed to the compressed uploader and must
    /// be 2D. For uncompressed formats, a compact mip chain is uploaded level
    /// by level; otherwise level 0 is uploaded and undersized buffers return
    /// [`TextureError::DataSizeMismatch`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_data(
        pixels: &[u8],
        size: &TextureSize,
        usages: TextureUsages,
        format: TextureFormat,
        texture_dimension: TextureDimension,
        texture_view_dimension: TextureViewDimension,
        filter_mode: FilterMode,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        if is_block_compressed(format) {
            if texture_dimension != TextureDimension::D2
                || texture_view_dimension != TextureViewDimension::D2
            {
                return Err(TextureError::InvalidDescriptor(
                    "compressed textures must be 2D".to_string(),
                ));
            }

            return Self::from_compressed(
                pixels,
                *size,
                format,
                usages,
                filter_mode,
                device,
                queue,
            );
        }

        let texture_descriptor = wgpu::TextureDescriptor {
            label: None,
            size: Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: size.depth_or_array_layers,
            },
            format,
            mip_level_count: size.mip_levels,
            sample_count: 1,
            dimension: texture_dimension,
            usage: usages,
            view_formats: &[],
            texture_binding_view_dimension: Some(texture_view_dimension),
        };
        let texture = device.create_texture(&texture_descriptor);

        let texture_view_descriptor = wgpu::TextureViewDescriptor {
            label: None,
            format: None,
            dimension: Some(texture_view_dimension),
            aspect: TextureAspect::All,
            base_mip_level: size.base_mip,
            mip_level_count: size.mip_levels.gt(&1).then_some(size.mip_levels),
            ..Default::default()
        };
        let texture_view = texture.create_view(&texture_view_descriptor);

        let texture_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            mag_filter: filter_mode.mag,
            min_filter: filter_mode.min,
            mipmap_filter: filter_mode.mipmap,
            lod_min_clamp: 0.0,
            lod_max_clamp: 100.0,
            ..Default::default()
        });

        let texture = Self::from_existing(
            texture,
            texture_view,
            texture_sampler,
            texture_view_dimension,
        );

        // Calculate bytes per row based on the format
        // Manual calculation instead of target_pixel_byte_cost() to avoid potential bugs
        let bytes_per_pixel = match format {
            TextureFormat::R8Unorm
            | TextureFormat::R8Snorm
            | TextureFormat::R8Uint
            | TextureFormat::R8Sint => 1,
            TextureFormat::Rg8Unorm
            | TextureFormat::Rg8Snorm
            | TextureFormat::Rg8Uint
            | TextureFormat::Rg8Sint => 2,
            TextureFormat::Rgba8Unorm
            | TextureFormat::Rgba8UnormSrgb
            | TextureFormat::Rgba8Snorm
            | TextureFormat::Rgba8Uint
            | TextureFormat::Rgba8Sint => 4,
            TextureFormat::R16Unorm
            | TextureFormat::R16Snorm
            | TextureFormat::R16Uint
            | TextureFormat::R16Sint
            | TextureFormat::R16Float => 2,
            TextureFormat::Rg16Unorm
            | TextureFormat::Rg16Snorm
            | TextureFormat::Rg16Uint
            | TextureFormat::Rg16Sint
            | TextureFormat::Rg16Float => 4,
            TextureFormat::Rgba16Unorm
            | TextureFormat::Rgba16Snorm
            | TextureFormat::Rgba16Uint
            | TextureFormat::Rgba16Sint
            | TextureFormat::Rgba16Float => 8,
            TextureFormat::R32Uint | TextureFormat::R32Sint | TextureFormat::R32Float => 4,
            TextureFormat::Rg32Uint | TextureFormat::Rg32Sint | TextureFormat::Rg32Float => 8,
            TextureFormat::Rgba32Uint | TextureFormat::Rgba32Sint | TextureFormat::Rgba32Float => {
                16
            }
            // Add other formats as needed
            _ => {
                // Fallback to the original method
                format
                    .target_pixel_byte_cost()
                    .expect("Need to acquire target pixel byte cost for correct texture mapping!")
            }
        };
        let calculated_bytes_per_row = size.width * bytes_per_pixel;

        // A compact chain is uploaded one level at a time. Row-padded
        // readbacks (for example the cube-map IBL descriptors) do not match the
        // compact length and keep the single-level upload below.
        if size.mip_levels > 1
            && mip_chain_byte_len(
                size.width,
                size.height,
                size.depth_or_array_layers,
                size.mip_levels,
                bytes_per_pixel,
            ) == Some(pixels.len())
        {
            write_mip_chain(texture.texture(), pixels, size, bytes_per_pixel, queue);
            return Ok(texture);
        }

        // Too little data: `write_texture` would leave the tail of the texture
        // undefined, so refuse the upload instead of corrupting it.
        validate_data_size(
            size.width,
            size.height,
            size.depth_or_array_layers,
            bytes_per_pixel,
            format,
            pixels.len(),
        )?;

        // Write the data into the texture buffer
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: texture.texture(),
                aspect: TextureAspect::All,
                origin: Origin3d::ZERO,
                mip_level: 0,
            },
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(calculated_bytes_per_row),
                rows_per_image: Some(size.height),
            },
            Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: size.depth_or_array_layers,
            },
        );

        Ok(texture)
    }

    /// Creates a `Depth32Float` depth texture with render-attachment and
    /// texture-binding usage.
    pub fn depth_texture(size: &Vector2<u32>, device: &Device, queue: &Queue) -> Texture {
        Self::from_descriptors_and_data(
            &WTextureDescriptor {
                label: Some("Depth Texture"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Depth32Float,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            &TextureViewDescriptor::default(),
            &SamplerDescriptor {
                address_mode_u: AddressMode::Repeat,
                address_mode_v: AddressMode::Repeat,
                address_mode_w: AddressMode::Repeat,
                mag_filter: WFilterMode::Linear,
                min_filter: WFilterMode::Linear,
                mipmap_filter: MipmapFilterMode::Nearest,
                lod_min_clamp: 0.0,
                lod_max_clamp: 100.0,
                ..Default::default()
            },
            None,
            device,
            queue,
        )
        // A depth texture is a pure render target: it is created without any
        // pixel data, so the upload validation inside cannot fail.
        .expect("depth textures carry no pixel data, so size validation cannot fail")
    }

    /// Creates a texture from explicit wgpu texture, view, and sampler
    /// descriptors, optionally uploading `data` for the given extent.
    ///
    /// Compressed custom textures are validated for 2D/single-layer layout and
    /// adapter support before creation.
    pub fn from_descriptors_and_data(
        texture_descriptor: &WTextureDescriptor,
        view_descriptor: &TextureViewDescriptor,
        sampler_descriptor: &SamplerDescriptor,
        data_and_size: Option<(&[u8], Extent3d)>,
        device: &Device,
        queue: &Queue,
    ) -> Result<Self, TextureError> {
        let texture_format = texture_descriptor.format;
        let compressed = is_block_compressed(texture_format);
        if compressed {
            validate_custom_compressed(
                texture_descriptor,
                view_descriptor,
                data_and_size.map(|(_, size)| size),
            )?;
            if !Self::format_supported(device, texture_format) {
                return Err(TextureError::UnsupportedFormat(texture_format));
            }
        }

        let texture = device.create_texture(texture_descriptor);
        let view = texture.create_view(view_descriptor);
        let sampler = device.create_sampler(sampler_descriptor);

        let view_dimension =
            view_descriptor
                .dimension
                .unwrap_or(match texture_descriptor.dimension {
                    TextureDimension::D1 => TextureViewDimension::D1,
                    TextureDimension::D2 => TextureViewDimension::D2,
                    TextureDimension::D3 => TextureViewDimension::D3,
                });
        let self_texture = Self::from_existing(texture, view, sampler, view_dimension);

        if let Some((data, size)) = data_and_size {
            if compressed {
                upload_compressed(
                    self_texture.texture(),
                    data,
                    texture_format,
                    size.width,
                    size.height,
                    texture_descriptor.mip_level_count,
                    queue,
                )?;
                return Ok(self_texture);
            }

            let bytes_per_pixel = texture_format
                .target_pixel_byte_cost()
                .expect("Need to acquire target pixel byte cost for correct texture mapping!");

            // Same guard as `from_data`: refuse an undersized upload rather
            // than leaving the tail of the texture undefined.
            validate_data_size(
                size.width,
                size.height,
                size.depth_or_array_layers,
                bytes_per_pixel,
                texture_format,
                data.len(),
            )?;

            queue.write_texture(
                TexelCopyTextureInfo {
                    texture: self_texture.texture(),
                    aspect: TextureAspect::All,
                    origin: Origin3d::ZERO,
                    mip_level: 0,
                },
                data,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size.width * bytes_per_pixel),
                    rows_per_image: Some(size.height),
                },
                size,
            );
        }

        Ok(self_texture)
    }

    /// Wraps an already created wgpu texture, view, and sampler.
    pub fn from_existing(
        texture: WTexture,
        view: TextureView,
        sampler: Sampler,
        view_dimension: TextureViewDimension,
    ) -> Self {
        Self {
            texture,
            view,
            sampler,
            view_dimension,
        }
    }

    /// Reads every mip level and layer back from the GPU into a `Rgba16Float`
    /// byte buffer.
    ///
    /// Uses chunked 256 MB readbacks with the required 256-byte row alignment.
    pub fn read_as_binary(&self, device: &Device, queue: &Queue) -> Result<Vec<u8>, TextureError> {
        // 256MB, hard enforced by WGPU. A buffer cannot be bigger than this, thus we need to read in chunks.
        const MAX_BUFFER_SIZE: u64 = 268_435_456;
        // In WGPU a buffer has to be aligned with 2^8 bytes.
        const ALIGN: u64 = 256;
        // We use the Rgba16Float format, that's 16 bits per channel, thus 4 * 16 = 64 bits per whole pixel, which is 64 bits / 8 bits per byte = 8 bytes
        const BYTES_PER_PIXEL: u64 = 8;

        let mut final_data = Vec::new();
        let mip_count = self.texture.mip_level_count();

        for mip_level in 0..mip_count {
            let mip_size = Extent3d {
                width: self.texture.width() >> mip_level,
                height: self.texture.height() >> mip_level,
                depth_or_array_layers: self.texture.depth_or_array_layers(),
            };

            let bytes_per_row = BYTES_PER_PIXEL * (mip_size.width as u64);
            let aligned_bytes_per_row = bytes_per_row.div_ceil(ALIGN) * ALIGN;

            // Calculate how many complete layers we can fit in one buffer
            let rows_per_layer = mip_size.height as u64;
            let bytes_per_layer = aligned_bytes_per_row * rows_per_layer;
            let layers_per_chunk = (MAX_BUFFER_SIZE / bytes_per_layer).max(1);

            // Process layers in chunks
            for layer_start in
                (0..mip_size.depth_or_array_layers).step_by(layers_per_chunk as usize)
            {
                let layer_count = ((mip_size.depth_or_array_layers - layer_start) as u64)
                    .min(layers_per_chunk) as u32;
                let chunk_size = bytes_per_layer * layer_count as u64;

                let buffer = device.create_buffer(&BufferDescriptor {
                    label: Some("Texture Read Buffer"),
                    size: chunk_size,
                    usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });

                let mut encoder =
                    device.create_command_encoder(&CommandEncoderDescriptor { label: None });
                encoder.copy_texture_to_buffer(
                    TexelCopyTextureInfo {
                        texture: &self.texture,
                        mip_level,
                        origin: Origin3d {
                            x: 0,
                            y: 0,
                            z: layer_start,
                        },
                        aspect: TextureAspect::All,
                    },
                    TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(aligned_bytes_per_row as u32),
                            rows_per_image: Some(mip_size.height),
                        },
                    },
                    Extent3d {
                        width: mip_size.width,
                        height: mip_size.height,
                        depth_or_array_layers: layer_count,
                    },
                );

                // Submit the "copy texture to buffer" command and wait for it to finish
                queue.submit([encoder.finish()]);
                poll_wait_texture(device, "Texture readback (copy to buffer)")?;

                // Mark buffer as readable by mapping it and wait for it to finish.
                // The callback result is captured because mapping can fail
                // independently of the poll status.
                let map_result = Arc::new(Mutex::new(None));
                let map_result_callback = Arc::clone(&map_result);
                buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        *map_result_callback.lock().unwrap() = Some(result);
                    });
                poll_wait_texture(device, "Texture readback (map buffer)")?;

                let map_result = map_result.lock().unwrap().take().ok_or_else(|| {
                    TextureError::Readback("buffer mapping callback did not run".into())
                })?;
                map_result.map_err(|error| {
                    TextureError::Readback(format!("buffer mapping failed: {error:?}"))
                })?;

                let mapped = buffer.slice(..).get_mapped_range().map_err(|error| {
                    TextureError::Readback(format!("failed to access mapped buffer: {error:?}"))
                })?;
                final_data.extend_from_slice(&mapped);
                drop(mapped);
                buffer.unmap();
            }
        }

        Ok(final_data)
    }

    /// Returns the underlying wgpu texture.
    pub fn texture(&self) -> &WTexture {
        &self.texture
    }

    /// Returns the texture view used for sampling and render attachments.
    pub fn view(&self) -> &TextureView {
        &self.view
    }

    /// Returns the sampler created for this texture.
    pub fn sampler(&self) -> &Sampler {
        &self.sampler
    }

    /// Returns the dimension of the texture view.
    pub fn view_dimension(&self) -> &TextureViewDimension {
        &self.view_dimension
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(
        width: u32,
        height: u32,
        depth_or_array_layers: u32,
        bpp: u32,
        actual: usize,
    ) -> DataSizeCheck {
        classify_data_size(width, height, depth_or_array_layers, bpp, actual)
    }

    #[test]
    fn exact_match_is_accepted() {
        // 4x4 Rgba8Unorm => 4 * 4 * 4 = 64 bytes for one layer.
        assert_eq!(classify(4, 4, 1, 4, 64), DataSizeCheck::Exact);
    }

    #[test]
    fn undersized_data_is_rejected() {
        assert_eq!(
            classify(4, 4, 1, 4, 63),
            DataSizeCheck::Undersized { required: 64 }
        );
    }

    #[test]
    fn array_layers_are_included_in_the_requirement() {
        // 2x2 Rgba8Unorm with 6 cube faces => 2 * 4 * 2 * 6 = 96 bytes.
        assert_eq!(classify(2, 2, 6, 4, 96), DataSizeCheck::Exact);
        // The old check ignored depth_or_array_layers and would have wrongly
        // flagged this 96-byte upload as a mismatch against 16 bytes.
        assert_eq!(
            classify(2, 2, 6, 4, 95),
            DataSizeCheck::Undersized { required: 96 }
        );
    }

    #[test]
    fn mip_chain_surplus_is_only_warned_about() {
        // A full mip chain over 6 cube faces carries far more data than a single
        // layer. This mirrors WorldEnvironment::textures_to_texture_descriptors,
        // which feeds read_as_binary() output into TextureDescriptor::Data. It
        // must stay a warning, not a hard error.
        let required = 2 * 4 * 2 * 6;
        let whole_chain = required * 3;
        assert_eq!(
            classify(2, 2, 6, 4, whole_chain),
            DataSizeCheck::Surplus { required }
        );
        assert!(validate_data_size(2, 2, 6, 4, TextureFormat::Rgba8Unorm, whole_chain).is_ok());
    }

    #[test]
    fn overflowing_extent_is_unvalidatable() {
        // u32::MAX squared overflows usize-independent of the real allocation.
        assert_eq!(
            classify(u32::MAX, u32::MAX, u32::MAX, 4, 0),
            DataSizeCheck::Unvalidatable
        );
    }

    #[test]
    fn validate_data_size_rejects_undersized_uploads() {
        let err = validate_data_size(4, 4, 1, 4, TextureFormat::Rgba8Unorm, 16);
        assert!(matches!(
            err,
            Err(TextureError::DataSizeMismatch {
                expected: 64,
                actual: 16,
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
                bytes_per_pixel: 4,
            })
        ));
    }

    #[test]
    fn validate_data_size_accepts_exact_and_surplus_uploads() {
        assert!(validate_data_size(4, 4, 1, 4, TextureFormat::Rgba8Unorm, 64).is_ok());
        assert!(validate_data_size(4, 4, 1, 4, TextureFormat::Rgba8Unorm, 4096).is_ok());
    }

    #[test]
    fn mip_chain_length_sums_every_level() {
        // 4x4 Rgba8Unorm: 64 + 16 + 4 bytes over three levels.
        assert_eq!(mip_chain_byte_len(4, 4, 1, 3, 4), Some(84));
        // Odd extents clamp at one, so 3x3 R8 has 9 + 1 bytes.
        assert_eq!(mip_chain_byte_len(3, 3, 1, 2, 1), Some(10));
        // Array layers are covered by every level: 2x2x6 Rgba8 has 96 + 24 bytes.
        assert_eq!(mip_chain_byte_len(2, 2, 6, 2, 4), Some(120));
    }

    #[test]
    fn compact_mip_chains_upload_every_level() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let base = vec![0x60u8; 4 * 4 * 4];
        let (chain, levels) = crate::build_mip_chain_8bit(&base, 4, 4, 4, false).expect("chain");

        let descriptor = TextureDescriptor::Data {
            pixels: chain,
            size: TextureSize {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: levels,
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: TextureFormat::Rgba8Unorm,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::linear(),
        };

        let texture = Texture::from_descriptor(&descriptor, &device, &queue).expect("upload");
        assert_eq!(texture.texture().mip_level_count(), levels);
    }

    #[test]
    fn base_only_uploads_still_accept_a_mip_count() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let descriptor = TextureDescriptor::Data {
            pixels: vec![0u8; 4 * 4 * 4],
            size: TextureSize {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
                base_mip: 0,
                mip_levels: 3,
            },
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: TextureFormat::Rgba8Unorm,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::linear(),
        };

        // A buffer that only covers the base level keeps the single-level
        // upload path instead of being rejected as undersized.
        let texture = Texture::from_descriptor(&descriptor, &device, &queue).expect("upload");
        assert_eq!(texture.texture().mip_level_count(), 3);
    }

    #[test]
    fn data_size_mismatch_error_message_reports_the_shortfall() {
        let err = TextureError::DataSizeMismatch {
            expected: 96,
            actual: 16,
            width: 2,
            height: 2,
            depth_or_array_layers: 6,
            bytes_per_pixel: 4,
        };
        let rendered = err.to_string();
        assert!(rendered.contains("96"), "{rendered}");
        assert!(rendered.contains("16"), "{rendered}");
        assert!(rendered.contains("2x2x6"), "{rendered}");
        assert!(std::error::Error::source(&err).is_none());
    }

    #[test]
    fn wrapped_errors_expose_their_source() {
        let io = std::io::Error::other("boom");
        assert!(std::error::Error::source(&TextureError::IOError(io)).is_some());
    }

    fn noop_with_bc() -> (Device, Queue) {
        wgpu::Device::noop(&wgpu::DeviceDescriptor {
            required_features: TextureFormat::Bc1RgbaUnormSrgb.required_features(),
            ..Default::default()
        })
    }

    fn dds_bytes(fourcc: &[u8; 4], width: u32, height: u32, mips: u32, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&height.to_le_bytes());
        bytes[16..20].copy_from_slice(&width.to_le_bytes());
        let flags: u32 = if mips > 1 { 0x2_0000 } else { 0 };
        bytes[8..12].copy_from_slice(&flags.to_le_bytes());
        bytes[28..32].copy_from_slice(&mips.to_le_bytes());
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[80..84].copy_from_slice(&0x4u32.to_le_bytes());
        bytes[84..88].copy_from_slice(fourcc);
        bytes.extend_from_slice(payload);
        bytes
    }

    fn compressed_size(width: u32, height: u32, mip_levels: u32) -> TextureSize {
        TextureSize {
            width,
            height,
            depth_or_array_layers: 1,
            base_mip: 0,
            mip_levels,
        }
    }

    #[test]
    fn compressed_descriptor_uploads_every_level() {
        let (device, queue) = noop_with_bc();
        let descriptor = TextureDescriptor::Compressed {
            pixels: vec![0x55; 8 + 8 + 8],
            size: compressed_size(4, 4, 3),
            format: TextureFormat::Bc1RgbaUnormSrgb,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            filter_mode: FilterMode::linear(),
        };

        let texture = Texture::from_descriptor(&descriptor, &device, &queue).expect("upload");
        assert_eq!(texture.texture().format(), TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(texture.texture().mip_level_count(), 3);
        assert_eq!(texture.texture().width(), 4);
        assert_eq!(texture.texture().height(), 4);
    }

    #[test]
    fn compressed_texture_extents_must_be_block_aligned() {
        let (device, queue) = noop_with_bc();
        let err = Texture::from_compressed(
            &[0x55; 16],
            compressed_size(5, 3, 1),
            TextureFormat::Bc1RgbaUnorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            FilterMode::linear(),
            &device,
            &queue,
        )
        .expect_err("odd extents");

        assert!(matches!(err, TextureError::InvalidDescriptor(_)));
    }

    #[test]
    fn compressed_data_must_cover_the_whole_chain() {
        let (device, queue) = noop_with_bc();
        let err = Texture::from_compressed(
            &[0x55; 8],
            compressed_size(4, 4, 3),
            TextureFormat::Bc1RgbaUnormSrgb,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            FilterMode::linear(),
            &device,
            &queue,
        )
        .expect_err("undersized chain");

        assert!(matches!(
            err,
            TextureError::CompressedDataSizeMismatch {
                expected: 24,
                actual: 8,
                width: 4,
                height: 4,
                mip_levels: 3,
            }
        ));
    }

    #[test]
    fn compressed_formats_require_the_adapter_feature() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let descriptor = TextureDescriptor::Compressed {
            pixels: vec![0x55; 8],
            size: compressed_size(4, 4, 1),
            format: TextureFormat::Bc1RgbaUnormSrgb,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            filter_mode: FilterMode::linear(),
        };

        assert!(matches!(
            Texture::from_descriptor(&descriptor, &device, &queue),
            Err(TextureError::UnsupportedFormat(
                TextureFormat::Bc1RgbaUnormSrgb
            ))
        ));

        let fallback =
            Texture::from_descriptor_or_fallback(&descriptor, &device, &queue).expect("fallback");
        assert_eq!(fallback.texture().format(), TextureFormat::Rgba8UnormSrgb);
        assert_eq!(fallback.texture().width(), 1);
        assert_eq!(fallback.texture().height(), 1);
    }

    #[test]
    fn bc5_falls_back_to_a_flat_normal() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let fallback =
            Texture::fallback_for(TextureFormat::Bc5RgUnorm, &device, &queue).expect("fallback");

        assert_eq!(fallback.texture().format(), TextureFormat::Rgba8Unorm);
        assert_eq!(fallback.texture().width(), 1);
    }

    #[test]
    fn dds_bytes_upload_as_a_compressed_texture() {
        let (device, queue) = noop_with_bc();
        let bytes = dds_bytes(b"DXT1", 4, 4, 1, &[0x55; 8]);
        let texture = Texture::from_dds_bytes(
            &bytes,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            &device,
            &queue,
        )
        .expect("DDS upload");

        assert_eq!(texture.texture().format(), TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(texture.texture().width(), 4);
        assert_eq!(texture.texture().mip_level_count(), 1);
    }

    #[test]
    fn data_descriptors_can_carry_compressed_formats() {
        let (device, queue) = noop_with_bc();
        let descriptor = TextureDescriptor::Data {
            pixels: vec![0x55; 8],
            size: compressed_size(4, 4, 1),
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            format: TextureFormat::Bc1RgbaUnormSrgb,
            texture_dimension: TextureDimension::D2,
            texture_view_dimension: TextureViewDimension::D2,
            filter_mode: FilterMode::linear(),
        };

        let texture = Texture::from_descriptor(&descriptor, &device, &queue).expect("upload");
        assert_eq!(texture.texture().format(), TextureFormat::Bc1RgbaUnormSrgb);
    }

    #[test]
    fn custom_descriptors_can_carry_compressed_formats() {
        let (device, queue) = noop_with_bc();
        let texture_descriptor = WTextureDescriptor {
            label: Some("BC1 custom"),
            size: Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Bc1RgbaUnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let texture = Texture::from_descriptors_and_data(
            &texture_descriptor,
            &TextureViewDescriptor::default(),
            &SamplerDescriptor::default(),
            Some((
                &[0x55; 8],
                Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
            )),
            &device,
            &queue,
        )
        .expect("upload");

        assert_eq!(texture.texture().format(), TextureFormat::Bc1RgbaUnormSrgb);
    }

    #[test]
    fn compressed_descriptors_reject_non_block_formats() {
        let (device, queue) = noop_with_bc();
        let descriptor = TextureDescriptor::Compressed {
            pixels: vec![0; 16],
            size: compressed_size(2, 2, 1),
            format: TextureFormat::Rgba8Unorm,
            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            filter_mode: FilterMode::linear(),
        };

        assert!(matches!(
            Texture::from_descriptor(&descriptor, &device, &queue),
            Err(TextureError::InvalidDescriptor(_))
        ));
    }
}
