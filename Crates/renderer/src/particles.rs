//! Instanced particle rendering shared by the 3D and 2D paths.
//!
//! Particles use a compact world-space quad instance instead of the fixed
//! model-matrix instance layout. Both positions and half-size axes are stored
//! per instance, so the vertex shader only expands a unit quad and does not
//! depend on the camera or simulation backend. That keeps CPU and future
//! compute simulation backends interchangeable: both write the same
//! [`ParticleInstance`] records and draw counts.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use bytemuck::{Pod, Zeroable};
use ignit_texture::{Texture, TextureDescriptor};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    ColorTargetState, ColorWrites, CommandEncoder, CompareFunction, DepthStencilState, Device,
    FragmentState, MultisampleState, PipelineLayout, PipelineLayoutDescriptor, PrimitiveState,
    PrimitiveTopology, Queue, RenderPass, RenderPipeline, RenderPipelineDescriptor,
    SamplerBindingType, ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages,
    TextureFormat, TextureSampleType, TextureView, TextureViewDimension, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexState, VertexStepMode,
};

/// A world-space particle quad ready for the vertex shader.
///
/// `axis_x` and `axis_y` are half-extent world-space vectors, not unit axes.
/// Baking billboard rotation, stretch, and the 2D/3D camera basis into these
/// vectors keeps the shader identical for every billboard mode and lets a GPU
/// simulation backend produce the same layout.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ParticleInstance {
    /// World-space quad center.
    pub position: [f32; 3],
    /// Padding to keep the struct 16-byte aligned.
    pub _pad0: f32,
    /// Half-width world-space axis.
    pub axis_x: [f32; 3],
    /// Padding to keep the struct 16-byte aligned.
    pub _pad1: f32,
    /// Half-height world-space axis.
    pub axis_y: [f32; 3],
    /// Padding to keep the struct 16-byte aligned.
    pub _pad2: f32,
    /// Linear RGBA color multiplied with the material tint and texture.
    pub color: [f32; 4],
    /// Atlas sub-rectangle as `[min_u, min_v, max_u, max_v]`.
    pub uv_rect: [f32; 4],
}

impl ParticleInstance {
    /// Size of one packed particle instance in bytes.
    pub const BYTE_SIZE: u64 = std::mem::size_of::<Self>() as u64;

    /// Returns the vertex-buffer layout of a particle instance stream.
    ///
    /// Five `float32x4` attributes are bound at shader locations `0..=4`,
    /// stepped once per particle.
    pub fn vertex_buffer_layout() -> VertexBufferLayout<'static> {
        const ATTRIBUTES: [VertexAttribute; 5] = [
            VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 16,
                shader_location: 1,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 32,
                shader_location: 2,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 48,
                shader_location: 3,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 64,
                shader_location: 4,
                format: VertexFormat::Float32x4,
            },
        ];

        VertexBufferLayout {
            array_stride: Self::BYTE_SIZE,
            step_mode: VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        }
    }
}

/// How particle fragments are blended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParticleBlendMode {
    /// Standard source-alpha blending.
    #[default]
    Alpha,
    /// Additive light contribution.
    Additive,
    /// Premultiplied alpha, for already-multiplied particle textures.
    Premultiplied,
    /// Alpha-tested opaque particle. The cutoff is stored as raw `f32` bits so
    /// the enum remains hashable for pipeline caches.
    Mask(u32),
}

impl ParticleBlendMode {
    /// Creates an alpha-mask blend mode with the given discard cutoff.
    pub fn mask(cutoff: f32) -> Self {
        Self::Mask(cutoff.to_bits())
    }

    /// Alpha cutoff for [`Self::Mask`], or `0.0` otherwise.
    pub fn cutoff(self) -> f32 {
        match self {
            Self::Mask(bits) => f32::from_bits(bits),
            _ => 0.0,
        }
    }

    /// Blend state used by the particle pipeline.
    pub fn blend_state(self) -> BlendState {
        match self {
            Self::Alpha => BlendState::ALPHA_BLENDING,
            Self::Additive => BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            },
            Self::Premultiplied => BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            },
            Self::Mask(_) => BlendState::REPLACE,
        }
    }
}

/// Material properties for one batch of particles.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleMaterial {
    /// 2D texture sampled by each particle. Atlas sub-rects are per instance.
    pub texture: TextureDescriptor,
    /// Blend mode used by the batch pipeline.
    pub blend_mode: ParticleBlendMode,
    /// Linear RGBA tint multiplied with per-instance color and texture.
    pub tint: [f32; 4],
    /// Whether the particle samples the scene light buffer with a simple
    /// camera-facing diffuse approximation.
    pub lit: bool,
}

impl Default for ParticleMaterial {
    fn default() -> Self {
        Self {
            texture: TextureDescriptor::uniform_rgba_white(true),
            blend_mode: ParticleBlendMode::Alpha,
            tint: [1.0, 1.0, 1.0, 1.0],
            lit: false,
        }
    }
}

/// Which renderer consumes a particle batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParticleRenderTarget {
    /// Main 3D scene renderer.
    #[default]
    Scene3D,
    /// World-2D overlay renderer.
    Scene2D,
}

/// One drawable particle batch.
#[derive(Debug, Clone)]
pub struct ParticleBatch {
    /// Instance buffer containing `count` packed [`ParticleInstance`] values.
    pub instances: Arc<Buffer>,
    /// Number of live instances to draw.
    pub count: u32,
    /// Material used by the batch.
    pub material: ParticleMaterial,
    /// Renderer target for the batch.
    pub target: ParticleRenderTarget,
    /// Sort key; larger values are drawn first for transparent batches.
    pub sort_key: f32,
    /// Stable owner id used to maintain deterministic ordering for equal keys.
    pub owner: u64,
}

/// ECS resource carrying the current frame's particle batches.
///
/// Simulation systems replace the list each frame; renderers snapshot it
/// without holding a lock across recording. The resource lives in the renderer
/// crate so both the renderer and the particle crate can use it without a
/// dependency cycle.
#[derive(Debug, Default)]
pub struct ParticleRenderList(RwLock<Vec<Arc<ParticleBatch>>>);

impl ParticleRenderList {
    /// Replaces the current batch list.
    pub fn replace(&self, batches: Vec<Arc<ParticleBatch>>) {
        *self.0.write().unwrap_or_else(|error| error.into_inner()) = batches;
    }

    /// Clears all batches.
    pub fn clear(&self) {
        self.0
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    /// Returns a snapshot of the current batches.
    pub fn snapshot(&self) -> Vec<Arc<ParticleBatch>> {
        self.0
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleMaterialUniform {
    tint: [f32; 4],
    params: [f32; 4],
}

struct MaterialResource {
    material: ParticleMaterial,
    _texture: Texture,
    _params: Buffer,
    bind_group: BindGroup,
}

/// Shared material texture/uniform cache and layout for both particle renderers.
struct ParticleMaterialStore {
    layout: BindGroupLayout,
    materials: Vec<MaterialResource>,
}

impl ParticleMaterialStore {
    fn new(device: &Device) -> Self {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::ParticleMaterialLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        Self {
            layout,
            materials: Vec::new(),
        }
    }

    fn ensure(&mut self, device: &Device, queue: &Queue, material: &ParticleMaterial) -> usize {
        if let Some(index) = self
            .materials
            .iter()
            .position(|entry| entry.material == *material)
        {
            return index;
        }

        let texture = Texture::from_descriptor_or_fallback(&material.texture, device, queue)
            .unwrap_or_else(|_| {
                Texture::from_descriptor(
                    &TextureDescriptor::uniform_rgba_white(true),
                    device,
                    queue,
                )
                .expect("uniform particle fallback texture must upload")
            });
        let premultiplied = matches!(
            material.blend_mode,
            ParticleBlendMode::Additive | ParticleBlendMode::Premultiplied
        );
        let uniform = ParticleMaterialUniform {
            tint: material.tint,
            params: [
                if material.lit { 1.0 } else { 0.0 },
                material.blend_mode.cutoff(),
                if premultiplied { 1.0 } else { 0.0 },
                0.0,
            ],
        };
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::ParticleMaterialUniform"),
            size: std::mem::size_of::<ParticleMaterialUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&params, 0, bytemuck::bytes_of(&uniform));

        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Ignit::ParticleMaterialBindGroup"),
            layout: &self.layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(texture.view()),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(texture.sampler()),
                },
            ],
        });

        self.materials.push(MaterialResource {
            material: material.clone(),
            _texture: texture,
            _params: params,
            bind_group,
        });
        self.materials.len() - 1
    }
}

/// GPU particle renderer used inside the 3D scene graph.
pub(crate) struct ParticleRenderer {
    scene_color_format: TextureFormat,
    materials: ParticleMaterialStore,
    shader: ShaderModule,
    pipeline_layout: PipelineLayout,
    pipelines: HashMap<ParticleBlendMode, RenderPipeline>,
}

impl ParticleRenderer {
    pub(crate) fn new(
        device: &Device,
        scene_color_format: TextureFormat,
        world_layout: &BindGroupLayout,
    ) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::Particle3DShader"),
            source: ShaderSource::Wgsl(PARTICLE_3D_WGSL.into()),
        });
        let materials = ParticleMaterialStore::new(device);
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::Particle3DPipelineLayout"),
            bind_group_layouts: &[Some(world_layout), Some(&materials.layout)],
            immediate_size: 0,
        });

        Self {
            scene_color_format,
            materials,
            shader,
            pipeline_layout,
            pipelines: HashMap::new(),
        }
    }

    fn pipeline(&mut self, device: &Device, blend_mode: ParticleBlendMode) -> &RenderPipeline {
        self.pipelines.entry(blend_mode).or_insert_with(|| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("Ignit::Particle3DPipeline"),
                layout: Some(&self.pipeline_layout),
                vertex: VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(ParticleInstance::vertex_buffer_layout())],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(ColorTargetState {
                        format: self.scene_color_format,
                        blend: Some(blend_mode.blend_state()),
                        write_mask: ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: Some(DepthStencilState {
                    format: TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        target_view: &TextureView,
        depth_view: &TextureView,
        world_bind_group: &BindGroup,
        batches: &[Arc<ParticleBatch>],
    ) {
        let mut draws: Vec<usize> = batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| batch.count > 0 && batch.target == ParticleRenderTarget::Scene3D)
            .map(|(index, _)| index)
            .collect();
        draws.sort_by(|&a, &b| {
            let a = &batches[a];
            let b = &batches[b];
            b.sort_key
                .total_cmp(&a.sort_key)
                .then_with(|| a.owner.cmp(&b.owner))
        });
        if draws.is_empty() {
            return;
        }

        let mut prepared = Vec::with_capacity(draws.len());
        for index in draws {
            let batch = &batches[index];
            let material_index = self.materials.ensure(device, queue, &batch.material);
            let _ = self.pipeline(device, batch.material.blend_mode);
            prepared.push((index, material_index));
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Ignit::Particle3DPass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, world_bind_group, &[]);

        for (batch_index, material_index) in prepared {
            let batch = &batches[batch_index];
            let pipeline = self
                .pipelines
                .get(&batch.material.blend_mode)
                .expect("particle pipeline was prepared");
            pass.set_pipeline(pipeline);
            pass.set_bind_group(1, &self.materials.materials[material_index].bind_group, &[]);
            pass.set_vertex_buffer(0, batch.instances.slice(..));
            pass.draw(0..6, 0..batch.count);
        }
    }
}

/// Standalone 2D particle renderer used through the world-2D overlay layer.
pub struct Particle2DRenderer {
    format: TextureFormat,
    materials: ParticleMaterialStore,
    shader: ShaderModule,
    pipeline_layout: PipelineLayout,
    camera_layout: BindGroupLayout,
    camera_buffer: Buffer,
    camera_bind_group: BindGroup,
    pipelines: HashMap<ParticleBlendMode, RenderPipeline>,
}

impl Particle2DRenderer {
    /// Creates a 2D particle renderer for the target surface format.
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::Particle2DShader"),
            source: ShaderSource::Wgsl(PARTICLE_2D_WGSL.into()),
        });
        let materials = ParticleMaterialStore::new(device);
        let camera_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::Particle2DCameraLayout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::Particle2DPipelineLayout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&materials.layout)],
            immediate_size: 0,
        });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::Particle2DCameraBuffer"),
            size: std::mem::size_of::<[[f32; 4]; 4]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Ignit::Particle2DCameraBindGroup"),
            layout: &camera_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        Self {
            format,
            materials,
            shader,
            pipeline_layout,
            camera_layout,
            camera_buffer,
            camera_bind_group,
            pipelines: HashMap::new(),
        }
    }

    /// Camera bind-group layout used by the 2D overlay layer.
    pub fn camera_layout(&self) -> &BindGroupLayout {
        &self.camera_layout
    }

    fn pipeline(&mut self, device: &Device, blend_mode: ParticleBlendMode) -> &RenderPipeline {
        self.pipelines.entry(blend_mode).or_insert_with(|| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("Ignit::Particle2DPipeline"),
                layout: Some(&self.pipeline_layout),
                vertex: VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(ParticleInstance::vertex_buffer_layout())],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(ColorTargetState {
                        format: self.format,
                        blend: Some(blend_mode.blend_state()),
                        write_mask: ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// Draws 2D particle batches sorted by `sort_key` into `target_view`.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        target_view: &TextureView,
        view_projection: [[f32; 4]; 4],
        batches: &[Arc<ParticleBatch>],
    ) {
        let mut draws: Vec<usize> = batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| batch.count > 0 && batch.target == ParticleRenderTarget::Scene2D)
            .map(|(index, _)| index)
            .collect();
        draws.sort_by(|&a, &b| {
            let a = &batches[a];
            let b = &batches[b];
            a.sort_key
                .total_cmp(&b.sort_key)
                .then_with(|| a.owner.cmp(&b.owner))
        });
        if draws.is_empty() {
            return;
        }

        queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::cast_slice(&view_projection),
        );

        let mut prepared = Vec::with_capacity(draws.len());
        for index in draws {
            let batch = &batches[index];
            let material_index = self.materials.ensure(device, queue, &batch.material);
            let _ = self.pipeline(device, batch.material.blend_mode);
            prepared.push((index, material_index));
        }

        let mut pass: RenderPass<'_> = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Ignit::Particle2DPass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.camera_bind_group, &[]);
        for (batch_index, material_index) in prepared {
            let batch = &batches[batch_index];
            let pipeline = self
                .pipelines
                .get(&batch.material.blend_mode)
                .expect("particle 2D pipeline was prepared");
            pass.set_pipeline(pipeline);
            pass.set_bind_group(1, &self.materials.materials[material_index].bind_group, &[]);
            pass.set_vertex_buffer(0, batch.instances.slice(..));
            pass.draw(0..6, 0..batch.count);
        }
    }
}

const PARTICLE_3D_WGSL: &str = r#"
struct CameraUniform {
    position: vec3<f32>,
    view_projection_matrix: mat4x4<f32>,
    perspective_view_projection_matrix: mat4x4<f32>,
};

struct Light {
    position: vec4<f32>,
    color: vec4<f32>,
    direction: vec4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<storage> light_store: array<Light>;

struct MaterialUniform {
    tint: vec4<f32>,
    params: vec4<f32>,
};

@group(1) @binding(0) var<uniform> material: MaterialUniform;
@group(1) @binding(1) var particle_texture: texture_2d<f32>;
@group(1) @binding(2) var particle_sampler: sampler;

struct VertexInput {
    @location(0) position: vec4<f32>,
    @location(1) axis_x: vec4<f32>,
    @location(2) axis_y: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv_rect: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) world_position: vec3<f32>,
    @location(3) normal: vec3<f32>,
};

@vertex
fn vs_main(input: VertexInput, @builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex_index % 6u];
    let world_position = input.position.xyz
        + input.axis_x.xyz * corner.x
        + input.axis_y.xyz * corner.y;

    var output: VertexOutput;
    output.clip_position = camera.perspective_view_projection_matrix * vec4<f32>(world_position, 1.0);
    output.color = input.color;
    output.uv = mix(input.uv_rect.xy, input.uv_rect.zw, corner * 0.5 + vec2<f32>(0.5, 0.5));
    output.world_position = world_position;
    let normal = cross(input.axis_x.xyz, input.axis_y.xyz);
    let length_sq = dot(normal, normal);
    output.normal = select(vec3<f32>(0.0, 0.0, 1.0), normal * inverseSqrt(max(length_sq, 1e-12)), length_sq > 1e-12);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(particle_texture, particle_sampler, input.uv);
    let alpha = texel.a * input.color.a * material.tint.a;
    if (material.params.y > 0.0 && alpha < material.params.y) {
        discard;
    }

    var rgb = texel.rgb * input.color.rgb * material.tint.rgb;
    if (material.params.x > 0.5) {
        let normal = normalize(input.normal);
        var diffuse = vec3<f32>(0.15);
        let light_count = arrayLength(&light_store);
        for (var index = 0u; index < light_count; index = index + 1u) {
            let light = light_store[index];
            let intensity = light.color.w;
            let light_type = light.direction.w;
            if (light_type < 0.5) {
                let to_light = light.position.xyz - input.world_position;
                let distance = length(to_light);
                let direction = normalize(to_light);
                let attenuation = 1.0 / (1.0 + distance * distance * 0.15);
                diffuse += light.color.rgb * intensity * attenuation * max(dot(normal, direction), 0.0);
            } else if (light_type < 1.5) {
                let direction = normalize(-light.direction.xyz);
                diffuse += light.color.rgb * intensity * max(dot(normal, direction), 0.0);
            } else {
                let to_light = light.position.xyz - input.world_position;
                let distance = length(to_light);
                let direction = normalize(to_light);
                let outer = light.params.y;
                let inner = outer * 0.5;
                let spot = clamp(
                    (dot(-direction, normalize(light.direction.xyz)) - inner) / max(outer - inner, 1e-4),
                    0.0,
                    1.0,
                );
                let attenuation = 1.0 / (1.0 + distance * distance * 0.15);
                diffuse += light.color.rgb * intensity * attenuation * spot * max(dot(normal, direction), 0.0);
            }
        }
        rgb = rgb * diffuse;
    }

    let blend_mode = material.params.z;
    if (blend_mode > 0.5) {
        // Additive and premultiplied modes use already-multiplied color.
        return vec4<f32>(rgb * alpha, alpha);
    }
    return vec4<f32>(rgb, alpha);
}
"#;

const PARTICLE_2D_WGSL: &str = r#"
struct CameraUniform {
    view_projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;

struct MaterialUniform {
    tint: vec4<f32>,
    params: vec4<f32>,
};

@group(1) @binding(0) var<uniform> material: MaterialUniform;
@group(1) @binding(1) var particle_texture: texture_2d<f32>;
@group(1) @binding(2) var particle_sampler: sampler;

struct VertexInput {
    @location(0) position: vec4<f32>,
    @location(1) axis_x: vec4<f32>,
    @location(2) axis_y: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) uv_rect: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs_main(input: VertexInput, @builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex_index % 6u];
    let world_position = input.position.xyz
        + input.axis_x.xyz * corner.x
        + input.axis_y.xyz * corner.y;

    var output: VertexOutput;
    output.clip_position = camera.view_projection * vec4<f32>(world_position, 1.0);
    output.color = input.color;
    output.uv = mix(input.uv_rect.xy, input.uv_rect.zw, corner * 0.5 + vec2<f32>(0.5, 0.5));
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(particle_texture, particle_sampler, input.uv);
    let alpha = texel.a * input.color.a * material.tint.a;
    if (material.params.y > 0.0 && alpha < material.params.y) {
        discard;
    }
    let rgb = texel.rgb * input.color.rgb * material.tint.rgb;
    if (material.params.z > 0.5) {
        return vec4<f32>(rgb * alpha, alpha);
    }
    return vec4<f32>(rgb, alpha);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particle_instance_is_five_vec4s() {
        assert_eq!(ParticleInstance::BYTE_SIZE, 80);
        assert_eq!(ParticleInstance::vertex_buffer_layout().array_stride, 80);
        assert_eq!(ParticleInstance::vertex_buffer_layout().attributes.len(), 5);
    }

    #[test]
    fn particle_3d_shader_projects_with_the_clip_matrix() {
        assert!(PARTICLE_3D_WGSL.contains("perspective_view_projection_matrix: mat4x4<f32>"));
        assert!(PARTICLE_3D_WGSL.contains(
            "camera.perspective_view_projection_matrix * vec4<f32>(world_position, 1.0)"
        ));
        assert!(
            !PARTICLE_3D_WGSL
                .contains("camera.view_projection_matrix * vec4<f32>(world_position, 1.0)")
        );
    }

    #[test]
    fn additive_blend_mode_is_one_one() {
        let state = ParticleBlendMode::Additive.blend_state();
        assert_eq!(state.color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(state.color.dst_factor, wgpu::BlendFactor::One);
    }

    #[test]
    fn material_cache_reuses_equal_materials() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut store = ParticleMaterialStore::new(&device);
        let material = ParticleMaterial::default();
        assert_eq!(store.ensure(&device, &queue, &material), 0);
        assert_eq!(store.ensure(&device, &queue, &material), 0);
    }

    #[test]
    fn particle_pipelines_compile_for_every_blend_mode() {
        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let layout = ignit_material_shader::make_world_bind_group_layout(&device);
        let mut renderer = ParticleRenderer::new(&device, TextureFormat::Rgba16Float, &layout);
        for mode in [
            ParticleBlendMode::Alpha,
            ParticleBlendMode::Additive,
            ParticleBlendMode::Premultiplied,
            ParticleBlendMode::mask(0.5),
        ] {
            let _ = renderer.pipeline(&device, mode);
        }

        let mut renderer_2d = Particle2DRenderer::new(&device, TextureFormat::Bgra8UnormSrgb);
        for mode in [
            ParticleBlendMode::Alpha,
            ParticleBlendMode::Additive,
            ParticleBlendMode::Premultiplied,
            ParticleBlendMode::mask(0.5),
        ] {
            let _ = renderer_2d.pipeline(&device, mode);
        }
    }
}
