//! Screen-space reflections for deferred opaque surfaces.
//!
//! One full-resolution ray march replaces the specular IBL term of polished
//! surfaces with radiance sampled from the rendered scene. A second pass copies
//! scene color, adds the reflection delta, and writes the target that the post
//! chain consumes.
//!
//! The pass only runs when reflections are enabled and the frame has a
//! deferred G-buffer; forward-only and transparent surfaces keep pure IBL.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use ignit_shader_preprocessor::{NodeRegistry, ShaderBuilder};
use wgpu::{
    BindGroup, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry,
    BindingType, BlendState, Buffer, BufferDescriptor, BufferUsages, Color, ColorTargetState,
    ColorWrites, CommandEncoder, Device, FragmentState, LoadOp, Operations,
    PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, TextureFormat, TextureSampleType,
    TextureView, TextureViewDimension, VertexState,
};

use crate::scene::PlanarReflection;
use ignit_ecs_bridge::MAX_PLANAR_REFLECTORS;

/// Shader nodes required by the trace shader.
///
/// `camera_uniform` provides the shared camera struct; `calculate_specular_ibl`
/// pulls in the IBL Fresnel and BRDF LUT helpers, so the reflected and
/// environment specular terms use exactly the same math.
const TRACE_NODES: &[&str] = &[
    "camera_uniform",
    "pbr_data_struct",
    "octahedral_normal",
    "ambient_intensity",
    "calculate_specular_ibl",
];

/// Longest world-space distance a reflection ray travels.
const MAX_DISTANCE: f32 = 30.0;
/// How far behind a depth sample a ray still counts as a hit.
const SURFACE_THICKNESS: f32 = 0.45;
/// Roughness below which reflections are applied at full strength.
pub(crate) const ROUGHNESS_FADE_START: f32 = 0.12;
/// Roughness at which reflections hand back to IBL.
pub(crate) const ROUGHNESS_FADE_END: f32 = 0.45;
/// Maximum march steps per pixel.
const MAX_STEPS: u32 = 64;
/// Bisection steps used to refine a hit or a surface crossing.
const REFINE_STEPS: u32 = 8;

/// Padded row stride in bytes for copying one `Depth32Float` row to a buffer.
///
/// WebGPU requires every copy row to be aligned to 256 bytes.
fn backface_row_bytes(width: u32) -> u32 {
    width.max(1).saturating_mul(4).div_ceil(256) * 256
}

/// Uniform data shared by the trace and composite passes.
///
/// The layout mirrors `ReflectionParams` in both reflection WGSL files.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ReflectionParams {
    pub full_size: [f32; 2],
    pub trace_size: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub is_perspective: f32,
    pub max_distance: f32,
    pub thickness: f32,
    pub roughness_fade_start: f32,
    pub roughness_fade_end: f32,
    pub intensity: f32,
    pub max_steps: u32,
    pub refine_steps: u32,
    /// Non-zero when the trace should add the screen-space light-glare target
    /// to reflected geometry hits.
    pub glare_enabled: u32,
    /// Non-zero when the trace should add the mirrored glare target to the
    /// primary planar reflection samples.
    pub planar_glare_enabled: u32,
    /// Number of active planar reflector planes, capped at
    /// [`MAX_PLANAR_REFLECTORS`].
    pub planar_count: u32,
    /// Row stride, in `f32` elements, of the padded back-face depth readback
    /// buffer.
    pub backface_stride: u32,
    pub _planar_pad: [u32; 2],
    /// `xyz` is a point on the plane, `w` is `1` when active.
    pub planar_planes: [[f32; 4]; MAX_PLANAR_REFLECTORS],
    /// `xyz` is the plane normal, `w` is the plane tolerance.
    pub planar_normals: [[f32; 4]; MAX_PLANAR_REFLECTORS],
}

impl ReflectionParams {
    pub(crate) fn new(
        full_size: [u32; 2],
        near: f32,
        far: f32,
        is_perspective: bool,
        intensity: f32,
        planars: &[PlanarReflection],
    ) -> Self {
        let width = full_size[0].max(1);
        let height = full_size[1].max(1);
        let mut planar_planes = [[0.0; 4]; MAX_PLANAR_REFLECTORS];
        let mut planar_normals = [[0.0; 4]; MAX_PLANAR_REFLECTORS];
        let count = planars.len().min(MAX_PLANAR_REFLECTORS);
        for (index, planar) in planars.iter().take(count).enumerate() {
            planar_planes[index] = [
                planar.plane_point.x,
                planar.plane_point.y,
                planar.plane_point.z,
                1.0,
            ];
            planar_normals[index] = [
                planar.plane_normal.x,
                planar.plane_normal.y,
                planar.plane_normal.z,
                planar.plane_tolerance,
            ];
        }
        Self {
            full_size: [width as f32, height as f32],
            trace_size: [width as f32, height as f32],
            near,
            far,
            is_perspective: if is_perspective { 1.0 } else { 0.0 },
            max_distance: MAX_DISTANCE,
            thickness: SURFACE_THICKNESS,
            roughness_fade_start: ROUGHNESS_FADE_START,
            roughness_fade_end: ROUGHNESS_FADE_END,
            intensity: intensity.max(0.0),
            max_steps: MAX_STEPS,
            refine_steps: REFINE_STEPS,
            glare_enabled: 0,
            planar_glare_enabled: 0,
            planar_count: count as u32,
            backface_stride: backface_row_bytes(width) / 4,
            _planar_pad: [0; 2],
            planar_planes,
            planar_normals,
        }
    }
}

fn texture_entry(binding: u32, sample_type: TextureSampleType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type,
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn planar_texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: false },
            view_dimension: TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn array_texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Sampler(SamplerBindingType::Filtering),
        count: None,
    }
}

fn storage_buffer_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn depth_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Depth,
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// Assembles the trace shader from the shared node libraries and the raw
/// reflection source.
fn trace_shader_source() -> String {
    let mut registry = NodeRegistry::new();
    registry
        .register_library(&ignit_shader_math::math_library())
        .expect("math node library");
    registry
        .register_library(&ignit_shader_engine::engine_library())
        .expect("engine node library");
    registry
        .register_library(&ignit_shader_pbr::pbr_library())
        .expect("PBR node library");

    let mut builder = ShaderBuilder::new(Arc::new(registry));
    builder
        .add_nodes(TRACE_NODES)
        .expect("reflection trace nodes");
    builder.add_source(include_str!("reflection_trace.wgsl"));
    builder.build()
}

fn params_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

struct TraceBindGroup {
    scene_color: TextureView,
    depth: TextureView,
    gbuffer: [TextureView; 3],
    environment_specular: TextureView,
    planar: TextureView,
    glare: TextureView,
    planar_glare: TextureView,
    probe: TextureView,
    backface_buffer: Buffer,
    bind_group: BindGroup,
}

struct CompositeBindGroup {
    raw: TextureView,
    scene_color: TextureView,
    deferred_scene_color: TextureView,
    bind_group: BindGroup,
}

pub(crate) struct ReflectionRenderer {
    trace_pipeline: RenderPipeline,
    trace_layout: BindGroupLayout,
    composite_pipeline: RenderPipeline,
    composite_layout: BindGroupLayout,
    params: Buffer,
    backface_buffer: Option<Buffer>,
    trace_cache: Option<TraceBindGroup>,
    composite_cache: Option<CompositeBindGroup>,
}

impl ReflectionRenderer {
    pub(crate) fn new(
        device: &Device,
        scene_color_format: TextureFormat,
        world_layout: &BindGroupLayout,
    ) -> Self {
        let trace_source = trace_shader_source();
        let trace_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::ReflectionTraceShader"),
            source: ShaderSource::Wgsl(trace_source.into()),
        });
        let composite_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::ReflectionCompositeShader"),
            source: ShaderSource::Wgsl(include_str!("reflection_composite.wgsl").into()),
        });

        let trace_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::ReflectionTraceLayout"),
            entries: &[
                texture_entry(0, TextureSampleType::Float { filterable: false }),
                depth_entry(1),
                texture_entry(2, TextureSampleType::Float { filterable: false }),
                texture_entry(3, TextureSampleType::Float { filterable: false }),
                texture_entry(4, TextureSampleType::Float { filterable: false }),
                params_entry(5),
                planar_texture_entry(6),
                texture_entry(7, TextureSampleType::Float { filterable: false }),
                texture_entry(8, TextureSampleType::Float { filterable: false }),
                planar_texture_entry(9),
                array_texture_entry(10),
                sampler_entry(11),
                storage_buffer_entry(12),
            ],
        });

        let composite_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::ReflectionCompositeLayout"),
            entries: &[
                texture_entry(0, TextureSampleType::Float { filterable: false }),
                texture_entry(1, TextureSampleType::Float { filterable: false }),
                params_entry(2),
                texture_entry(3, TextureSampleType::Float { filterable: false }),
            ],
        });

        let trace_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::ReflectionTracePipelineLayout"),
            bind_group_layouts: &[Some(world_layout), Some(&trace_layout)],
            immediate_size: 0,
        });
        let trace_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::ReflectionTracePipeline"),
            layout: Some(&trace_pipeline_layout),
            vertex: VertexState {
                module: &trace_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &trace_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format: TextureFormat::Rgba16Float,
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

        let composite_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::ReflectionCompositePipelineLayout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let composite_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::ReflectionCompositePipeline"),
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
                    format: scene_color_format,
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

        let params = device.create_buffer(&BufferDescriptor {
            label: Some("Ignit::ReflectionParams"),
            size: std::mem::size_of::<ReflectionParams>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            trace_pipeline,
            trace_layout,
            composite_pipeline,
            composite_layout,
            params,
            backface_buffer: None,
            trace_cache: None,
            composite_cache: None,
        }
    }

    /// Upload this frame's parameters. Call once before recording the passes.
    pub(crate) fn update_params(&self, queue: &Queue, params: ReflectionParams) {
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
    }

    /// Drop cached bind groups. Call when reflections are not in use so pooled
    /// render targets are not kept alive by the cache.
    pub(crate) fn clear_cache(&mut self) {
        self.trace_cache = None;
        self.composite_cache = None;
    }

    /// Ray-march the depth buffer into `target`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_trace(
        &mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
        world_bind_group: &BindGroup,
        scene_color: &TextureView,
        depth: &TextureView,
        gbuffer: [&TextureView; 3],
        environment_specular: &TextureView,
        planar: &TextureView,
        glare: &TextureView,
        planar_glare: &TextureView,
        probe: &TextureView,
        probe_sampler: &Sampler,
        backface_depth: &wgpu::Texture,
        resolution: [u32; 2],
        target: &TextureView,
    ) {
        let width = resolution[0].max(1);
        let height = resolution[1].max(1);
        let row_bytes = backface_row_bytes(width);
        let buffer_size = u64::from(row_bytes) * u64::from(height);
        let recreate = self
            .backface_buffer
            .as_ref()
            .is_none_or(|buffer| buffer.size() != buffer_size);
        if recreate {
            self.backface_buffer = Some(device.create_buffer(&BufferDescriptor {
                label: Some("Ignit::ReflectionBackfaceDepthBuffer"),
                size: buffer_size,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let backface_buffer = self
            .backface_buffer
            .as_ref()
            .expect("reflection back-face depth buffer was allocated")
            .clone();
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: backface_depth,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::DepthOnly,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &backface_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let cache_hit = self.trace_cache.as_ref().is_some_and(|cache| {
            cache.scene_color == *scene_color
                && cache.depth == *depth
                && cache.gbuffer[0] == *gbuffer[0]
                && cache.gbuffer[1] == *gbuffer[1]
                && cache.gbuffer[2] == *gbuffer[2]
                && cache.environment_specular == *environment_specular
                && cache.planar == *planar
                && cache.glare == *glare
                && cache.planar_glare == *planar_glare
                && cache.probe == *probe
                && cache.backface_buffer == backface_buffer
        });

        if !cache_hit {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Ignit::ReflectionTraceBindGroup"),
                layout: &self.trace_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(scene_color),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(gbuffer[0]),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(gbuffer[1]),
                    },
                    BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(gbuffer[2]),
                    },
                    BindGroupEntry {
                        binding: 5,
                        resource: self.params.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(planar),
                    },
                    BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(environment_specular),
                    },
                    BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(glare),
                    },
                    BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(planar_glare),
                    },
                    BindGroupEntry {
                        binding: 10,
                        resource: wgpu::BindingResource::TextureView(probe),
                    },
                    BindGroupEntry {
                        binding: 11,
                        resource: wgpu::BindingResource::Sampler(probe_sampler),
                    },
                    BindGroupEntry {
                        binding: 12,
                        resource: backface_buffer.as_entire_binding(),
                    },
                ],
            });
            self.trace_cache = Some(TraceBindGroup {
                scene_color: scene_color.clone(),
                depth: depth.clone(),
                gbuffer: [gbuffer[0].clone(), gbuffer[1].clone(), gbuffer[2].clone()],
                environment_specular: environment_specular.clone(),
                planar: planar.clone(),
                glare: glare.clone(),
                planar_glare: planar_glare.clone(),
                probe: probe.clone(),
                backface_buffer,
                bind_group,
            });
        }

        let bind_group = &self
            .trace_cache
            .as_ref()
            .expect("trace bind group cache was filled")
            .bind_group;

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::ReflectionTrace"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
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

        pass.set_pipeline(&self.trace_pipeline);
        pass.set_bind_group(0, world_bind_group, &[]);
        pass.set_bind_group(1, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Composite the reflection delta over `scene_color`.
    pub(crate) fn record_composite(
        &mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
        raw: &TextureView,
        scene_color: &TextureView,
        deferred_scene_color: &TextureView,
        target: &TextureView,
    ) {
        let cache_hit = self.composite_cache.as_ref().is_some_and(|cache| {
            cache.raw == *raw
                && cache.scene_color == *scene_color
                && cache.deferred_scene_color == *deferred_scene_color
        });

        if !cache_hit {
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Ignit::ReflectionCompositeBindGroup"),
                layout: &self.composite_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(raw),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(scene_color),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: self.params.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(deferred_scene_color),
                    },
                ],
            });
            self.composite_cache = Some(CompositeBindGroup {
                raw: raw.clone(),
                scene_color: scene_color.clone(),
                deferred_scene_color: deferred_scene_color.clone(),
                bind_group,
            });
        }

        let bind_group = &self
            .composite_cache
            .as_ref()
            .expect("composite bind group cache was filled")
            .bind_group;

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::ReflectionComposite"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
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
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Vector3;

    #[test]
    fn reflection_params_match_the_shader_layout() {
        use std::mem::offset_of;

        assert_eq!(std::mem::size_of::<ReflectionParams>(), 208);
        assert_eq!(offset_of!(ReflectionParams, full_size), 0);
        assert_eq!(offset_of!(ReflectionParams, trace_size), 8);
        assert_eq!(offset_of!(ReflectionParams, near), 16);
        assert_eq!(offset_of!(ReflectionParams, far), 20);
        assert_eq!(offset_of!(ReflectionParams, is_perspective), 24);
        assert_eq!(offset_of!(ReflectionParams, max_distance), 28);
        assert_eq!(offset_of!(ReflectionParams, thickness), 32);
        assert_eq!(offset_of!(ReflectionParams, intensity), 44);
        assert_eq!(offset_of!(ReflectionParams, max_steps), 48);
        assert_eq!(offset_of!(ReflectionParams, glare_enabled), 56);
        assert_eq!(offset_of!(ReflectionParams, planar_glare_enabled), 60);
        assert_eq!(offset_of!(ReflectionParams, planar_count), 64);
        assert_eq!(offset_of!(ReflectionParams, backface_stride), 68);
        assert_eq!(offset_of!(ReflectionParams, planar_planes), 80);
        assert_eq!(offset_of!(ReflectionParams, planar_normals), 144);
    }

    #[test]
    fn trace_size_matches_the_render_resolution() {
        let params = ReflectionParams::new([1920, 1080], 0.1, 1000.0, true, 1.0, &[]);
        assert_eq!(params.full_size, [1920.0, 1080.0]);
        assert_eq!(params.trace_size, [1920.0, 1080.0]);
        assert_eq!(params.backface_stride, 1920);
    }

    #[test]
    fn backface_stride_aligns_rows_to_256_bytes() {
        assert_eq!(backface_row_bytes(1), 256);
        assert_eq!(backface_row_bytes(64), 256);
        assert_eq!(backface_row_bytes(65), 512);

        let params = ReflectionParams::new([100, 50], 0.1, 100.0, true, 1.0, &[]);
        assert_eq!(params.backface_stride, 128);
    }

    #[test]
    fn planar_params_encode_the_planes_and_tolerance() {
        let planars = [
            PlanarReflection {
                plane_point: Vector3::new(1.0, 2.0, 3.0),
                plane_normal: Vector3::new(0.0, 1.0, 0.0),
                plane_tolerance: 0.25,
            },
            PlanarReflection {
                plane_point: Vector3::new(0.0, 1.5, -1.8),
                plane_normal: Vector3::new(0.0, 0.0, 1.0),
                plane_tolerance: 0.05,
            },
        ];
        let params = ReflectionParams::new([640, 480], 0.1, 100.0, true, 1.0, &planars);

        assert_eq!(params.planar_count, 2);
        assert_eq!(params.planar_planes[0], [1.0, 2.0, 3.0, 1.0]);
        assert_eq!(params.planar_normals[0], [0.0, 1.0, 0.0, 0.25]);
        assert_eq!(params.planar_planes[1], [0.0, 1.5, -1.8, 1.0]);
        assert_eq!(params.planar_normals[1], [0.0, 0.0, 1.0, 0.05]);
        assert_eq!(params.planar_planes[2], [0.0; 4]);
    }

    #[test]
    fn trace_shader_parses_and_validates() {
        let source = trace_shader_source();
        let module = wgpu::naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("reflection trace WGSL failed to parse: {error:?}"));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("reflection trace WGSL failed validation: {error:?}"));
    }

    #[test]
    fn composite_shader_parses_and_validates() {
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("reflection_composite.wgsl"))
            .unwrap_or_else(|error| panic!("reflection composite WGSL failed to parse: {error:?}"));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator.validate(&module).unwrap_or_else(|error| {
            panic!("reflection composite WGSL failed validation: {error:?}")
        });
    }
}
