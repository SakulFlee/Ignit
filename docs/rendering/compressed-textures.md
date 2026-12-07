# Compressed textures

Ignit can upload block-compressed textures directly to the GPU. DDS is the
first supported container; the upload path is shared so future containers can
reuse it. Compressed material textures cut VRAM use and sampling bandwidth
compared with RGBA8, which matters most in scenes with large material sets and
on mobile.

## Supported formats

A `.dds` file is detected by its case-insensitive extension in
`TextureDescriptor::File`. The same mip data can be supplied in memory through
`TextureDescriptor::Compressed` or the raw upload constructor
`Texture::from_compressed`; `Texture::from_dds_bytes` parses an in-memory DDS
file first.

| DDS FourCC | DXGI format | wgpu format | Colour space |
|------------|-------------|-------------|--------------|
| `DXT1` | 71 / 72 | `Bc1RgbaUnorm` / `Bc1RgbaUnormSrgb` | sRGB for the legacy FourCC |
| `DXT5` | 77 / 78 | `Bc3RgbaUnorm` / `Bc3RgbaUnormSrgb` | sRGB for the legacy FourCC |
| `ATI2`, `BC5U` | 83 | `Bc5RgUnorm` | Linear |
| `BC5S` | 84 | `Bc5RgSnorm` | Linear |
| — | 98 / 99 | `Bc7RgbaUnorm` / `Bc7RgbaUnormSrgb` | From the DX10 header |

Legacy DXT1 and DXT5 carry no colour-space flag, so the loader treats them as
sRGB. Use a DX10 file when a BC1/BC3 texture must stay linear, or describe the
bytes explicitly with `TextureDescriptor::Compressed` and the linear format.
BC5 is always linear because it normally stores normals.

The following are intentionally rejected:

- uncompressed DDS files;
- cube maps, volume textures, and texture arrays;
- BC4, BC6H, and unknown FourCC/DXGI values;
- dimensions that are not multiples of the 4x4 block size.

The last rule comes from wgpu: a compressed texture's base extent must be
block-aligned. A 5x3 DDS is rejected instead of being silently stretched.

## Mip and row-pitch rules

Block-compressed formats store 4x4 texel blocks:

| Formats | Bytes per block |
|---------|-----------------|
| BC1 | 8 |
| BC3, BC5, BC7 | 16 |

For a mip level with virtual extent `w x h`:

```text
blocks_x       = ceil(w / 4)
blocks_y       = ceil(h / 4)
bytes_per_row  = blocks_x * block_bytes
rows_per_image = blocks_y
physical_size  = blocks_x * 4 x blocks_y * 4
level_bytes    = blocks_x * blocks_y * block_bytes
```

Mip levels halve the virtual extent, clamping at one:
`w = max(1, base_width >> level)`. A level smaller than 4x4 still occupies a
full block, so a 4x4 BC1 texture has three levels of 8 bytes each (24 bytes
total), and an 8x8 BC3 texture has levels of 64 and 16 bytes (80 bytes total).

The mip chain is stored base level first and tightly packed. There is no row
padding between levels and no 256-byte alignment requirement for
`Queue::write_texture`; the 256-byte rule applies to buffer-to-texture copies,
which this path does not use. A DDS payload must contain every declared level.
The raw constructors warn when the supplied chain is longer than the expected
block layout; a short payload is rejected instead of leaving the tail of the
texture undefined.

DDS files without the mipmap-count flag are treated as single-level. A declared
count larger than the full chain is clamped to the chain the extents can hold.
The loader does not generate mip chains for DDS; unlike PNG/JPEG imports, the
file is expected to carry the levels it wants to sample. The engine-side helper
`build_mip_chain_8bit` only handles uncompressed 8-bit data.

`TextureSize` in a descriptor describes the virtual extent. The uploader rounds
each level up to whole blocks when it calls `write_texture`.

## Adapter support and fallback

BC formats require wgpu's `TEXTURE_COMPRESSION_BC` feature. `AppContext`
requests it only when the selected adapter reports it. Desktop Vulkan, D3D12,
and Metal adapters normally support BC. Android GPUs commonly expose only
ETC2/EAC and ASTC, and iOS exposes ETC2/EAC and ASTC, so BC may be unavailable
there.

Use `Texture::format_supported(device, format)` to check before building a
descriptor. The strict constructors (`Texture::from_descriptor`,
`Texture::from_compressed`, `Texture::from_dds_bytes`) return
`TextureError::UnsupportedFormat` when the adapter cannot sample the format.

Material realization uses `Texture::from_descriptor_or_fallback`, which handles
only `UnsupportedFormat`: it logs the format once, then substitutes a neutral
1x1 texture so the model keeps rendering.

| Requested format | Fallback |
|------------------|----------|
| sRGB BC1/BC3/BC7 | Opaque white `Rgba8UnormSrgb` |
| BC5 unorm/snorm | Flat normal `Rgba8Unorm` |
| Other linear compressed formats | Opaque white `Rgba8Unorm` |

Missing files, corrupt DDS payloads, and invalid descriptors still return an
error; only adapter capability falls back. On a mobile target without BC, a DDS
material therefore renders a placeholder and logs a warning instead of making
the whole model disappear.

`TextureDescriptor::Data` and `TextureDescriptor::Custom` also accept
block-compressed formats, but only as a single-layer 2D texture. The uploader
uses the same block layout and rejects other layouts with
`TextureError::InvalidDescriptor`.

## Testing

The texture crate covers layout, upload, format validation, and the fallback
path with wgpu's noop device:

```shell
cargo test -p ignit_texture
```

The all-in-one example renders a generated BC1 DDS sign in the hallway:

```shell
cd Examples/all-in-one && cargo run
```

On a desktop adapter with BC support the sign shows its texture. On an adapter
without BC it shows the fallback and logs:

```text
<path>: texture format Bc1RgbaUnormSrgb is not supported by this adapter; using a 1x1 fallback
```

The iOS simulator runs on the host Mac's Metal device and may expose BC even
when a physical iOS device does not, so treat the simulator as a smoke test
rather than a mobile capability check.

## KTX2 and Basis evaluation

DDS is not a glTF image format, so glTF assets keep their PNG/JPEG images. The
cross-platform glTF answer is KTX2 with the `KHR_texture_basisu` extension and
Basis Universal supercompression (ETC1S or UASTC). A Basis payload can be
transcoded to the format the target actually supports: BC1/BC3/BC7 on desktop,
ETC2/EAC on most mobile GPUs, and ASTC on newer mobile GPUs.

Two implementation paths were evaluated:

1. **Runtime transcoding.** Parse the KTX2 container with the `ktx2` crate and
   transcode with `basis-universal`, then upload through
   `TextureDescriptor::Compressed`. This needs `TEXTURE_COMPRESSION_ETC2` and
   `TEXTURE_COMPRESSION_ASTC` in addition to BC. It keeps one universal asset,
   but adds a C++ transcoder and build-time cost to every target.
2. **Offline conversion.** Have `ignit convert` invoke KTX-Software (`ktx` /
   `toktx`) and store per-platform KTX2 variants (BC7 for desktop, ASTC for
   mobile). The runtime only needs a container reader and the matching
   compressed upload; there is no transcoder dependency, but the asset
   pipeline produces more files and needs the external tool.

The recommended path is offline conversion first: the CLI already owns asset
conversion, and avoiding a native transcoder keeps mobile builds simple. A
runtime transcoder can be added later if a single universal asset becomes a
requirement. Either path can reuse the block uploader and fallback rules
documented here.

This is tracked as a follow-up to DDS support; it is not implemented yet.
Follow-up issue title: `feat(texture): add KTX2/Basis Universal transcoding`.
