//! Raymarched volumetric cloud pass with temporal reprojection and cloud
//! shadows.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use cgmath::{Matrix4, Point3, SquareMatrix, Vector2};
use ignit_ecs_bridge::CloudQuality;
use wgpu::{
    AddressMode, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindGroupLayoutEntry as LayoutEntry, BindingResource, BindingType,
    BlendState, BufferBindingType, BufferDescriptor, BufferUsages, Color, ColorTargetState,
    ColorWrites, CommandEncoder, ComputePassDescriptor, ComputePipeline, ComputePipelineDescriptor,
    Device, Extent3d, FilterMode, FragmentState, LoadOp, Operations, Origin3d,
    PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp,
    TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDimension, VertexState,
};

use crate::scene::VolumetricClouds;

const CLOUD_CLOUD_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const CLOUD_DEPTH_FORMAT: TextureFormat = TextureFormat::R32Float;
const CLOUD_SHADOW_FORMAT: TextureFormat = TextureFormat::R8Unorm;
const CLOUD_PARAMS_BYTES: usize = 432;
const HISTORY_CURRENT_WEIGHT: f32 = 0.1;
const HEIGHT_MAP_SIZE: u32 = 256;
const HEIGHT_MAP_OCTAVES: [(u32, f32); 3] = [(2, 0.55), (4, 0.3), (8, 0.15)];
const CLOUD_NOISE_SIZE: u32 = 512;
const CLOUD_NOISE_TILE_CELLS: u32 = 16;
const CLOUD_PASS_WGSL: &str = include_str!("clouds.wgsl");
const CLOUD_COMPOSITE_WGSL: &str = include_str!("cloud_composite.wgsl");
const CLOUD_SHADOW_RESOLVE_WGSL: &str = include_str!("cloud_shadow_resolve.wgsl");

fn create_shadow_texture(
    device: &Device,
    queue: &Queue,
    label: &'static str,
    width: u32,
    height: u32,
) -> (Texture, TextureView) {
    let width = width.max(1);
    let height = height.max(1);
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: CLOUD_SHADOW_FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let white = vec![255u8; (width * height) as usize];
    queue.write_texture(
        TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        &white,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width),
            rows_per_image: Some(height),
        },
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    (texture, view)
}

fn create_shadow_buffer(device: &Device, queue: &Queue, width: u32, height: u32) -> wgpu::Buffer {
    let width = width.max(1);
    let height = height.max(1);
    let buffer = device.create_buffer(&BufferDescriptor {
        label: Some("Ignit::CloudShadowBuffer"),
        size: (2 + width * height) as u64 * 4,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut data = vec![1.0f32; (2 + width * height) as usize];
    data[0] = width as f32;
    data[1] = height as f32;
    let bytes: Vec<u8> = data.iter().flat_map(|value| value.to_le_bytes()).collect();
    queue.write_buffer(&buffer, 0, &bytes);
    buffer
}

/// Builds a deterministic, tileable 2D height field in `0..=255`.
///
/// Each octave uses a periodic value-noise lattice with a power-of-two cell
/// count so the texture wraps seamlessly in both axes. The result is
/// normalized to the full `R8Unorm` range before upload.
fn generate_height_map(size: u32) -> Vec<u8> {
    let size = size.max(2);
    let mut values = vec![0.0f32; (size * size) as usize];
    for (octave, &(frequency, amplitude)) in HEIGHT_MAP_OCTAVES.iter().enumerate() {
        let cells = frequency.max(2);
        let seed = 0x9E37_79B9u32 ^ (octave as u32).wrapping_mul(0x85EB_CA6B);
        let lattice_len = (cells * cells) as usize;
        let mut lattice = vec![0.0f32; lattice_len];
        for y in 0..cells {
            for x in 0..cells {
                let index = (y * cells + x) as usize;
                lattice[index] = lattice_hash(x, y, seed);
            }
        }
        for y in 0..size {
            let gy = (y as f32 + 0.5) / size as f32 * cells as f32;
            let y0 = gy.floor() as u32;
            let fy = gy - gy.floor();
            let sy = fy * fy * (3.0 - 2.0 * fy);
            let y0 = y0 % cells;
            let y1 = (y0 + 1) % cells;
            for x in 0..size {
                let gx = (x as f32 + 0.5) / size as f32 * cells as f32;
                let x0 = gx.floor() as u32;
                let fx = gx - gx.floor();
                let sx = fx * fx * (3.0 - 2.0 * fx);
                let x0 = x0 % cells;
                let x1 = (x0 + 1) % cells;
                let a = lattice[(y0 * cells + x0) as usize];
                let b = lattice[(y0 * cells + x1) as usize];
                let c = lattice[(y1 * cells + x0) as usize];
                let d = lattice[(y1 * cells + x1) as usize];
                let value = (a + (b - a) * sx) + ((c + (d - c) * sx) - (a + (b - a) * sx)) * sy;
                values[(y * size + x) as usize] += value * amplitude;
            }
        }
    }

    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let range = (max - min).max(1.0e-5);
    values
        .into_iter()
        .map(|value| (((value - min) / range).clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

/// Builds a tileable 2-channel cloud noise map in `0..=255`.
///
/// R stores the normalized two-octave base fBm and G stores the normalized two
/// high-frequency octaves. Combining them with the layer's `detail` weight
/// reproduces the original four-octave cloud fBm with one texture fetch instead
/// of sixteen per-pixel hashes.
fn generate_cloud_noise_map(size: u32) -> Vec<u8> {
    let size = size.max(CLOUD_NOISE_TILE_CELLS * 4);
    let mut low = vec![0.0f32; (size * size) as usize];
    let mut high = vec![0.0f32; (size * size) as usize];
    for (octave, frequency) in [1u32, 2, 4, 8].into_iter().enumerate() {
        let cells = CLOUD_NOISE_TILE_CELLS * frequency;
        let seed = 0x51ED_2701u32 ^ (octave as u32).wrapping_mul(0x9E37_79B9);
        let mut lattice = vec![0.0f32; (cells * cells) as usize];
        for y in 0..cells {
            for x in 0..cells {
                lattice[(y * cells + x) as usize] = lattice_hash(x, y, seed);
            }
        }
        let amplitude = 0.5f32.powi(octave as i32 + 1);
        let target = if octave < 2 { &mut low } else { &mut high };
        for y in 0..size {
            let gy = (y as f32 + 0.5) / size as f32 * cells as f32;
            let y0 = gy.floor() as u32 % cells;
            let y1 = (y0 + 1) % cells;
            let fy = gy - gy.floor();
            let sy = fy * fy * (3.0 - 2.0 * fy);
            for x in 0..size {
                let gx = (x as f32 + 0.5) / size as f32 * cells as f32;
                let x0 = gx.floor() as u32 % cells;
                let x1 = (x0 + 1) % cells;
                let fx = gx - gx.floor();
                let sx = fx * fx * (3.0 - 2.0 * fx);
                let a = lattice[(y0 * cells + x0) as usize];
                let b = lattice[(y0 * cells + x1) as usize];
                let c = lattice[(y1 * cells + x0) as usize];
                let d = lattice[(y1 * cells + x1) as usize];
                let value = (a + (b - a) * sx) + ((c + (d - c) * sx) - (a + (b - a) * sx)) * sy;
                target[(y * size + x) as usize] += value * amplitude;
            }
        }
    }
    // Normalize each band by its total weight: low = 0.5 + 0.25, high =
    // 0.125 + 0.0625. This matches `cloud_fbm`'s weighted average.
    let low_sum = 0.75;
    let high_sum = 0.1875;
    let mut pixels = Vec::with_capacity((size * size * 2) as usize);
    for (l, h) in low.iter().zip(high.iter()) {
        pixels.push((((l / low_sum).clamp(0.0, 1.0)) * 255.0).round() as u8);
        pixels.push((((h / high_sum).clamp(0.0, 1.0)) * 255.0).round() as u8);
    }
    pixels
}

fn lattice_hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_274_126_177));
    h = (h ^ (h >> 13)).wrapping_mul(1_103_515_245);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

struct CloudTargets {
    _cloud_textures: [Texture; 2],
    cloud_views: [TextureView; 2],
    _depth_textures: [Texture; 2],
    depth_views: [TextureView; 2],
}

impl CloudTargets {
    fn new(device: &Device, width: u32, height: u32) -> Self {
        let create = |label: &'static str, format: TextureFormat| {
            let texture = device.create_texture(&TextureDescriptor {
                label: Some(label),
                size: Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&Default::default());
            (texture, view)
        };

        let (cloud0, view0) = create("Ignit::CloudHistory0", CLOUD_CLOUD_FORMAT);
        let (cloud1, view1) = create("Ignit::CloudHistory1", CLOUD_CLOUD_FORMAT);
        let (depth0, depth_view0) = create("Ignit::CloudDepthHistory0", CLOUD_DEPTH_FORMAT);
        let (depth1, depth_view1) = create("Ignit::CloudDepthHistory1", CLOUD_DEPTH_FORMAT);

        Self {
            _cloud_textures: [cloud0, cloud1],
            cloud_views: [view0, view1],
            _depth_textures: [depth0, depth1],
            depth_views: [depth_view0, depth_view1],
        }
    }
}

/// Owns the raymarch and composite pipelines, temporal history, and per-frame
/// cloud parameters.
pub struct CloudRenderer {
    cloud_pipeline: RenderPipeline,
    cloud_layout: BindGroupLayout,
    composite_pipeline: RenderPipeline,
    composite_layout: BindGroupLayout,
    resolve_pipeline: ComputePipeline,
    resolve_layout: BindGroupLayout,
    params_buffer: wgpu::Buffer,
    _height_texture: Texture,
    height_view: TextureView,
    height_sampler: Sampler,
    _noise_texture: Texture,
    noise_view: TextureView,
    noise_sampler: Sampler,
    _shadow_texture: Texture,
    shadow_view: TextureView,
    shadow_buffer: wgpu::Buffer,
    fallback_shadow_buffer: wgpu::Buffer,
    shadow_generation: u64,
    targets: Option<CloudTargets>,
    width: u32,
    height: u32,
    current: usize,
    history_valid: bool,
    previous_view_projection: Option<Matrix4<f32>>,
    pending_view_projection: Option<Matrix4<f32>>,
    pending_camera_present: bool,
    temporal_enabled: bool,
    settings_key: Option<u64>,
    frame_index: u32,
}

impl CloudRenderer {
    pub fn new(device: &Device, queue: &Queue, target_format: TextureFormat) -> Self {
        let cloud_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::CloudsShader"),
            source: ShaderSource::Wgsl(CLOUD_PASS_WGSL.into()),
        });
        let composite_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::CloudCompositeShader"),
            source: ShaderSource::Wgsl(CLOUD_COMPOSITE_WGSL.into()),
        });
        let resolve_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::CloudShadowResolveShader"),
            source: ShaderSource::Wgsl(CLOUD_SHADOW_RESOLVE_WGSL.into()),
        });

        let cloud_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::CloudsLayout"),
            entries: &[
                LayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 5,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                LayoutEntry {
                    binding: 6,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 7,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let cloud_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::CloudsPipelineLayout"),
            bind_group_layouts: &[Some(&cloud_layout)],
            immediate_size: 0,
        });
        let cloud_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::CloudsPipeline"),
            layout: Some(&cloud_pipeline_layout),
            vertex: VertexState {
                module: &cloud_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &cloud_shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(ColorTargetState {
                        format: CLOUD_CLOUD_FORMAT,
                        blend: Some(BlendState::REPLACE),
                        write_mask: ColorWrites::ALL,
                    }),
                    Some(ColorTargetState {
                        format: CLOUD_DEPTH_FORMAT,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    }),
                    Some(ColorTargetState {
                        format: CLOUD_SHADOW_FORMAT,
                        blend: Some(BlendState::REPLACE),
                        write_mask: ColorWrites::ALL,
                    }),
                ],
                compilation_options: Default::default(),
            }),
            depth_stencil: None,
            primitive: PrimitiveState::default(),
            cache: None,
            multisample: Default::default(),
            multiview_mask: None,
        });

        let composite_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::CloudCompositeLayout"),
            entries: &[composite_entry(0), composite_entry(1)],
        });
        let composite_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::CloudCompositePipelineLayout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let composite_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::CloudCompositePipeline"),
            layout: Some(&composite_pipeline_layout),
            vertex: VertexState {
                module: &composite_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &composite_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format: target_format,
                    blend: Some(BlendState::REPLACE),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            depth_stencil: None,
            primitive: PrimitiveState::default(),
            cache: None,
            multisample: Default::default(),
            multiview_mask: None,
        });

        let resolve_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::CloudShadowResolveLayout"),
            entries: &[
                LayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                LayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let resolve_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::CloudShadowResolvePipelineLayout"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve_pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Ignit::CloudShadowResolvePipeline"),
            layout: Some(&resolve_pipeline_layout),
            module: &resolve_shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        let params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Ignit::CloudParams"),
            size: CLOUD_PARAMS_BYTES as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let height_texture = device.create_texture(&TextureDescriptor {
            label: Some("Ignit::CloudHeightNoise"),
            size: Extent3d {
                width: HEIGHT_MAP_SIZE,
                height: HEIGHT_MAP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let height_view = height_texture.create_view(&Default::default());
        let height_pixels = generate_height_map(HEIGHT_MAP_SIZE);
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &height_texture,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &height_pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(HEIGHT_MAP_SIZE),
                rows_per_image: Some(HEIGHT_MAP_SIZE),
            },
            Extent3d {
                width: HEIGHT_MAP_SIZE,
                height: HEIGHT_MAP_SIZE,
                depth_or_array_layers: 1,
            },
        );
        let height_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Ignit::CloudHeightSampler"),
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });

        let noise_texture = device.create_texture(&TextureDescriptor {
            label: Some("Ignit::CloudNoise"),
            size: Extent3d {
                width: CLOUD_NOISE_SIZE,
                height: CLOUD_NOISE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rg8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let noise_view = noise_texture.create_view(&Default::default());
        let noise_pixels = generate_cloud_noise_map(CLOUD_NOISE_SIZE);
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &noise_texture,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &noise_pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(CLOUD_NOISE_SIZE * 2),
                rows_per_image: Some(CLOUD_NOISE_SIZE),
            },
            Extent3d {
                width: CLOUD_NOISE_SIZE,
                height: CLOUD_NOISE_SIZE,
                depth_or_array_layers: 1,
            },
        );
        let noise_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Ignit::CloudNoiseSampler"),
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });

        let (shadow_texture, shadow_view) =
            create_shadow_texture(device, queue, "Ignit::CloudShadowFallback", 1, 1);
        let shadow_buffer = create_shadow_buffer(device, queue, 1, 1);
        let fallback_shadow_buffer = create_shadow_buffer(device, queue, 1, 1);

        Self {
            cloud_pipeline,
            cloud_layout,
            composite_pipeline,
            composite_layout,
            resolve_pipeline,
            resolve_layout,
            params_buffer,
            _height_texture: height_texture,
            height_view,
            height_sampler,
            _noise_texture: noise_texture,
            noise_view,
            noise_sampler,
            _shadow_texture: shadow_texture,
            shadow_view,
            shadow_buffer,
            fallback_shadow_buffer,
            shadow_generation: 0,
            targets: None,
            width: 0,
            height: 0,
            current: 0,
            history_valid: false,
            previous_view_projection: None,
            pending_view_projection: None,
            pending_camera_present: false,
            temporal_enabled: true,
            settings_key: None,
            frame_index: 0,
        }
    }

    pub fn reset_history(&mut self) {
        self.current = 0;
        self.history_valid = false;
        self.previous_view_projection = None;
        self.pending_view_projection = None;
        self.pending_camera_present = false;
        self.settings_key = None;
    }

    fn ensure_targets(&mut self, device: &Device, queue: &Queue, resolution: Vector2<u32>) {
        let width = resolution.x.max(1);
        let height = resolution.y.max(1);
        if self.width == width && self.height == height && self.targets.is_some() {
            return;
        }
        self.width = width;
        self.height = height;
        self.targets = Some(CloudTargets::new(device, width, height));
        let (shadow_texture, shadow_view) =
            create_shadow_texture(device, queue, "Ignit::CloudShadow", width, height);
        self._shadow_texture = shadow_texture;
        self.shadow_view = shadow_view;
        self.shadow_buffer = create_shadow_buffer(device, queue, width, height);
        self.shadow_generation = self.shadow_generation.wrapping_add(1);
        self.reset_history();
    }

    /// Storage buffer holding the current screen-space cloud shadow data.
    pub fn shadow_buffer(&self) -> &wgpu::Buffer {
        &self.shadow_buffer
    }

    /// Permanent 1×1 unshadowed buffer for views that cannot use the main
    /// screen-space cloud shadow map (planar reflections and cube probe).
    pub fn fallback_shadow_buffer(&self) -> &wgpu::Buffer {
        &self.fallback_shadow_buffer
    }

    /// Bumped when the screen-space shadow target is reallocated.
    pub fn shadow_generation(&self) -> u64 {
        self.shadow_generation
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        config: &VolumetricClouds,
        resolution: Vector2<u32>,
        view_projection: Option<Matrix4<f32>>,
        camera_position: Option<Point3<f32>>,
    ) {
        self.ensure_targets(device, queue, resolution);
        self.temporal_enabled = config.temporal_history;

        let key = cloud_settings_key(&config.layer, config.quality);
        let settings_changed = self.settings_key != Some(key);
        if !self.temporal_enabled || settings_changed {
            self.reset_history();
        }
        self.settings_key = Some(key);

        if self.history_valid {
            match (self.previous_view_projection, view_projection) {
                (Some(previous), Some(current)) => {
                    if matrix_max_delta(&previous, &current) > 1.0 {
                        self.history_valid = false;
                    }
                }
                _ => self.history_valid = false,
            }
        }
        let history_valid =
            self.history_valid && view_projection.is_some() && camera_position.is_some();
        let current_weight = if history_valid {
            HISTORY_CURRENT_WEIGHT
        } else {
            1.0
        };

        let current_vp = view_projection.unwrap_or_else(|| Matrix4::from_scale(1.0));
        let previous_vp = if history_valid {
            self.previous_view_projection.unwrap_or(current_vp)
        } else {
            current_vp
        };
        let inverse_current = current_vp
            .invert()
            .unwrap_or_else(|| Matrix4::from_scale(1.0));
        let inverse_previous = previous_vp
            .invert()
            .unwrap_or_else(|| Matrix4::from_scale(1.0));
        let position = camera_position.unwrap_or_else(|| Point3::new(0.0, 0.0, 0.0));
        let frame = self.frame_index as f32;
        self.frame_index = self.frame_index.wrapping_add(1);

        let data = cloud_params_data(
            &inverse_current,
            &previous_vp,
            &inverse_previous,
            position,
            config,
            current_weight,
            history_valid,
            frame,
            resolution,
        );
        queue.write_buffer(&self.params_buffer, 0, &data);

        self.pending_view_projection = view_projection;
        self.pending_camera_present = camera_position.is_some();
    }

    pub fn complete_frame(&mut self) {
        self.history_valid = self.temporal_enabled
            && self.pending_view_projection.is_some()
            && self.pending_camera_present;
        if let Some(view_projection) = self.pending_view_projection {
            self.previous_view_projection = Some(view_projection);
        }
        if self.temporal_enabled
            && self.pending_view_projection.is_some()
            && self.pending_camera_present
        {
            self.current = 1 - self.current;
        }
    }

    #[cfg(test)]
    pub fn history_is_valid(&self) -> bool {
        self.history_valid
    }

    pub fn record_clouds(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        depth_view: &TextureView,
    ) {
        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        let previous = 1 - self.current;
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Ignit::CloudsBindGroup"),
            layout: &self.cloud_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: self.params_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(depth_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(&targets.cloud_views[previous]),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(&targets.depth_views[previous]),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::TextureView(&self.height_view),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: BindingResource::Sampler(&self.height_sampler),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: BindingResource::TextureView(&self.noise_view),
                },
                BindGroupEntry {
                    binding: 7,
                    resource: BindingResource::Sampler(&self.noise_sampler),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::Clouds"),
            color_attachments: &[
                Some(RenderPassColorAttachment {
                    view: &targets.cloud_views[self.current],
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &targets.depth_views[self.current],
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        }),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &self.shadow_view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        }),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
            ],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.cloud_pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);

        let resolve_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Ignit::CloudShadowResolveBindGroup"),
            layout: &self.resolve_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&self.shadow_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: self.shadow_buffer.as_entire_binding(),
                },
            ],
        });
        let mut resolve_pass = encoder.begin_compute_pass(&ComputePassDescriptor {
            label: Some("Cloud Shadow Resolve"),
            ..Default::default()
        });
        resolve_pass.set_pipeline(&self.resolve_pipeline);
        resolve_pass.set_bind_group(0, &resolve_bind_group, &[]);
        resolve_pass.dispatch_workgroups(
            self.width.max(1).div_ceil(8),
            self.height.max(1).div_ceil(8),
            1,
        );
    }

    pub fn record_composite(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        scene_color: &TextureView,
        target_view: &TextureView,
    ) {
        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Ignit::CloudCompositeBindGroup"),
            layout: &self.composite_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(scene_color),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&targets.cloud_views[self.current]),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::CloudComposite"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.composite_pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn composite_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: false },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn cloud_settings_key(
    layer: &ignit_world_environment::CloudLayerParameters,
    quality: CloudQuality,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    layer.hash(&mut hasher);
    quality.steps().hash(&mut hasher);
    quality.light_steps().hash(&mut hasher);
    hasher.finish()
}

#[allow(clippy::too_many_arguments)]
fn cloud_params_data(
    inverse_view_projection: &Matrix4<f32>,
    previous_view_projection: &Matrix4<f32>,
    inverse_previous_view_projection: &Matrix4<f32>,
    camera_position: Point3<f32>,
    config: &VolumetricClouds,
    current_weight: f32,
    history_valid: bool,
    frame: f32,
    resolution: Vector2<u32>,
) -> [u8; CLOUD_PARAMS_BYTES] {
    let mut data = [0u8; CLOUD_PARAMS_BYTES];
    write_matrix(&mut data, 0, inverse_view_projection);
    write_matrix(&mut data, 64, previous_view_projection);
    write_matrix(&mut data, 128, inverse_previous_view_projection);
    write_f32(&mut data, 192, camera_position.x);
    write_f32(&mut data, 196, camera_position.y);
    write_f32(&mut data, 200, camera_position.z);

    let layer = &config.layer;
    write_f32(&mut data, 208, layer.coverage);
    write_f32(&mut data, 212, layer.softness);
    write_f32(&mut data, 216, layer.density);
    write_f32(&mut data, 220, layer.scale);
    write_f32(&mut data, 224, layer.altitude);
    write_f32(&mut data, 228, layer.thickness);
    write_f32(&mut data, 232, layer.detail);

    write_f32(&mut data, 240, layer.offset[0]);
    write_f32(&mut data, 244, layer.offset[1]);
    write_f32(&mut data, 248, config.cloud_drift[0]);
    write_f32(&mut data, 252, config.cloud_drift[1]);

    write_f32(&mut data, 256, layer.lit_color[0]);
    write_f32(&mut data, 260, layer.lit_color[1]);
    write_f32(&mut data, 264, layer.lit_color[2]);
    write_f32(&mut data, 268, layer.sun_strength);
    write_f32(&mut data, 272, layer.shadow_color[0]);
    write_f32(&mut data, 276, layer.shadow_color[1]);
    write_f32(&mut data, 280, layer.shadow_color[2]);

    write_f32(&mut data, 288, config.sun_direction[0]);
    write_f32(&mut data, 292, config.sun_direction[1]);
    write_f32(&mut data, 296, config.sun_direction[2]);
    write_f32(&mut data, 304, config.sun_color[0]);
    write_f32(&mut data, 308, config.sun_color[1]);
    write_f32(&mut data, 312, config.sun_color[2]);
    write_f32(&mut data, 316, config.exposure);

    write_colour(&mut data, 320, config.day_zenith);
    write_colour(&mut data, 336, config.day_horizon);
    write_colour(&mut data, 352, config.night_zenith);
    write_colour(&mut data, 368, config.night_horizon);

    write_f32(&mut data, 384, current_weight);
    write_f32(&mut data, 388, if history_valid { 1.0 } else { 0.0 });
    write_f32(&mut data, 392, config.shadow_strength);
    write_f32(&mut data, 396, frame);

    write_u32(&mut data, 400, config.quality.steps());
    write_u32(&mut data, 404, config.quality.light_steps());
    write_f32(&mut data, 416, resolution.x.max(1) as f32);
    write_f32(&mut data, 420, resolution.y.max(1) as f32);
    data
}

fn write_colour(data: &mut [u8], offset: usize, colour: [f32; 3]) {
    write_f32(data, offset, colour[0]);
    write_f32(data, offset + 4, colour[1]);
    write_f32(data, offset + 8, colour[2]);
}

fn write_f32(data: &mut [u8], offset: usize, value: f32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_matrix(data: &mut [u8], offset: usize, matrix: &Matrix4<f32>) {
    let columns = [matrix.x, matrix.y, matrix.z, matrix.w];
    for (column_index, column) in columns.iter().enumerate() {
        for (row_index, value) in [column.x, column.y, column.z, column.w].iter().enumerate() {
            let slot = offset + (column_index * 4 + row_index) * 4;
            data[slot..slot + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
}

fn matrix_max_delta(a: &Matrix4<f32>, b: &Matrix4<f32>) -> f32 {
    let mut max_delta: f32 = 0.0;
    for (left, right) in [a.x, a.y, a.z, a.w].into_iter().zip([b.x, b.y, b.z, b.w]) {
        for (left, right) in [left.x, left.y, left.z, left.w]
            .into_iter()
            .zip([right.x, right.y, right.z, right.w])
        {
            max_delta = max_delta.max((left - right).abs());
        }
    }
    max_delta
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs_bridge::CloudSettings;
    use ignit_world_environment::GeneratedSkyParameters;

    fn test_config(mode: ignit_ecs_bridge::CloudMode) -> VolumetricClouds {
        let settings = CloudSettings {
            mode,
            ..CloudSettings::default()
        };
        let sky = GeneratedSkyParameters::default();
        VolumetricClouds {
            layer: settings.layer,
            quality: settings.quality,
            temporal_history: settings.temporal_history,
            shadow_strength: settings.shadow_strength,
            sun_direction: sky.sun_direction(),
            sun_color: sky.palette.sun_color,
            exposure: sky.exposure,
            day_zenith: sky.palette.day_zenith,
            day_horizon: sky.palette.day_horizon,
            night_zenith: sky.palette.night_zenith,
            night_horizon: sky.palette.night_horizon,
            cloud_drift: [0.25, -0.5],
        }
    }

    #[test]
    fn cloud_params_pack_the_wgsl_layout() {
        let config = test_config(ignit_ecs_bridge::CloudMode::Volume);
        let inverse = Matrix4::from_scale(1.0);
        let previous = Matrix4::from_scale(1.0);
        let bytes = cloud_params_data(
            &inverse,
            &previous,
            &inverse,
            Point3::new(1.0, 2.0, 3.0),
            &config,
            0.1,
            true,
            7.0,
            Vector2::new(640, 360),
        );
        assert_eq!(bytes.len(), 432);
        let f32_at = |bytes: &[u8], offset: usize| {
            f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        assert_eq!(f32_at(&bytes, 192), 1.0);
        assert_eq!(f32_at(&bytes, 196), 2.0);
        assert_eq!(f32_at(&bytes, 200), 3.0);
        assert_eq!(f32_at(&bytes, 208), config.layer.coverage);
        assert_eq!(f32_at(&bytes, 228), config.layer.thickness);
        assert_eq!(f32_at(&bytes, 248), 0.25);
        assert_eq!(f32_at(&bytes, 252), -0.5);
        assert_eq!(f32_at(&bytes, 384), 0.1);
        assert_eq!(f32_at(&bytes, 388), 1.0);
        assert_eq!(f32_at(&bytes, 396), 7.0);
        assert_eq!(
            u32::from_le_bytes(bytes[400..404].try_into().unwrap()),
            config.quality.steps()
        );
        assert_eq!(f32_at(&bytes, 416), 640.0);
        assert_eq!(f32_at(&bytes, 420), 360.0);

        // Toggling history validity updates only the settings row.
        let second = cloud_params_data(
            &inverse,
            &previous,
            &inverse,
            Point3::new(1.0, 2.0, 3.0),
            &config,
            1.0,
            false,
            8.0,
            Vector2::new(640, 360),
        );
        assert_eq!(f32_at(&second, 388), 0.0);
    }

    #[test]
    fn cloud_height_map_is_deterministic_tileable_and_varied() {
        let size = 64usize;
        let map = generate_height_map(size as u32);
        assert_eq!(map.len(), size * size);
        assert_eq!(map, generate_height_map(size as u32));

        let min = *map.iter().min().expect("height map min");
        let max = *map.iter().max().expect("height map max");
        assert_eq!(min, 0);
        assert_eq!(max, 255);

        let mut max_neighbor_delta = 0u8;
        for y in 0..size {
            for x in 0..size {
                let here = map[y * size + x];
                let right = map[y * size + (x + 1) % size];
                let down = map[((y + 1) % size) * size + x];
                max_neighbor_delta = max_neighbor_delta
                    .max(here.abs_diff(right))
                    .max(here.abs_diff(down));
            }
        }
        assert!(
            max_neighbor_delta <= 40,
            "height map should wrap without a seam (max neighbor delta {max_neighbor_delta})"
        );
    }

    #[test]
    fn cloud_noise_map_is_deterministic_and_varied() {
        let map = generate_cloud_noise_map(64);
        assert_eq!(map.len(), 64 * 64 * 2);
        assert_eq!(map, generate_cloud_noise_map(64));
        let min = *map.iter().min().expect("noise min");
        let max = *map.iter().max().expect("noise max");
        assert!(max > min + 32, "noise map has contrast");
        // Both channels are used.
        let channel_min = map.iter().skip(1).step_by(2).min().copied().unwrap();
        let channel_max = map.iter().skip(1).step_by(2).max().copied().unwrap();
        assert!(channel_max > channel_min);
    }

    #[test]
    fn cloud_shaders_parse_and_validate() {
        for (name, source) in [
            ("clouds", CLOUD_PASS_WGSL),
            ("cloud composite", CLOUD_COMPOSITE_WGSL),
            ("cloud shadow resolve", CLOUD_SHADOW_RESOLVE_WGSL),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|error| panic!("{name} WGSL failed to parse: {error:?}"));
            let mut validator = wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|error| panic!("{name} WGSL failed validation: {error:?}"));
        }
    }
}
