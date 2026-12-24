//! Per-object motion-vector pass for temporal anti-aliasing.
//!
//! [`MotionTarget`] renders each opaque model's position-only transform into
//! a pair of targets: the previous frame's UV for the visible surface point
//! and that point's distance from the previous camera. The pass rasterizes
//! with the current jittered view-projection and depth-tests against the
//! scene depth buffer, so only visible opaque (and alpha-masked) fragments
//! write motion vectors. The TAA resolve uses these targets to reproject
//! moving geometry instead of relying on the camera-only fallback.

use std::collections::HashMap;
use std::sync::Arc;

use cgmath::{InnerSpace, Matrix4, Point3};
use ignit_cull::CullResources;
use ignit_instance::Instance;
use ignit_material_shader::{MaterialShader, RenderQueue};
use ignit_model::Model;
use wgpu::{
    BindGroup, BindGroupEntry, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType,
    BlendState, BufferBindingType, BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites,
    CommandEncoder, CompareFunction, DepthStencilState, Device, FragmentState, IndexFormat, LoadOp,
    Operations, PipelineLayout, PipelineLayoutDescriptor, PrimitiveState, Queue,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, TextureFormat,
    TextureView, VertexBufferLayout, VertexFormat, VertexState,
};

const MOTION_WGSL: &str = include_str!("motion.wgsl");

/// Format of the previous-UV motion target (`x`, `y` in texture UV space).
pub const MOTION_UV_FORMAT: TextureFormat = TextureFormat::Rg16Float;
/// Format of the previous-camera-distance target. Negative values mark pixels
/// without a valid motion vector.
pub const MOTION_DEPTH_FORMAT: TextureFormat = TextureFormat::R32Float;

/// Number of floats in the motion uniform buffer: two 4x4 matrices and one
/// padded vec4.
const MOTION_PARAMS_FLOATS: usize = 16 + 16 + 4;
const MOTION_PARAMS_BYTES: usize = MOTION_PARAMS_FLOATS * 4;

/// Owns the motion-vector pipeline layout, uniform parameters, and per-material
/// pipelines shared by all opaque draws.
pub struct MotionTarget {
    shader: ShaderModule,
    pipeline_layout: PipelineLayout,
    bind_group: BindGroup,
    params_buffer: wgpu::Buffer,
    pipelines: HashMap<u64, RenderPipeline>,
}

impl MotionTarget {
    /// Creates the motion pass shader and uniform resources.
    pub fn new(device: &Device) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::TaaMotionShader"),
            source: ShaderSource::Wgsl(MOTION_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::TaaMotionBindGroupLayout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::TaaMotionPipelineLayout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Ignit::TaaMotionParams"),
            size: MOTION_PARAMS_BYTES as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Ignit::TaaMotionBindGroup"),
            layout: &bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(params_buffer.as_entire_buffer_binding()),
            }],
        });

        Self {
            shader,
            pipeline_layout,
            bind_group,
            params_buffer,
            pipelines: HashMap::new(),
        }
    }

    /// Writes the frame's current and previous jittered view-projection
    /// matrices and the previous camera position.
    pub fn write_params(
        &self,
        queue: &Queue,
        current_clip_from_world: Matrix4<f32>,
        previous_clip_from_world: Matrix4<f32>,
        previous_camera_position: Point3<f32>,
    ) {
        let mut data = Vec::with_capacity(MOTION_PARAMS_BYTES);
        push_matrix(&mut data, &current_clip_from_world);
        push_matrix(&mut data, &previous_clip_from_world);
        push_point(&mut data, previous_camera_position);
        queue.write_buffer(&self.params_buffer, 0, &data);
    }

    /// Ensures a motion pipeline exists for `material`, returning whether the
    /// material can write motion vectors.
    fn ensure_pipeline(&mut self, device: &Device, material: &MaterialShader) -> bool {
        let program = material.program();
        let program_id = program.id();
        if self.pipelines.contains_key(&program_id) {
            return true;
        }

        let Some(Some(vertex_layout)) = program.vertex_buffer_layouts().first().cloned() else {
            return false;
        };
        // The velocity shader only reads position at location 0. Materials
        // whose first vertex layout does not expose a vec3 position cannot use
        // the generic motion pipeline; TAA falls back to the depth path.
        if !vertex_layout.attributes.iter().any(|attribute| {
            attribute.shader_location == 0 && attribute.format == VertexFormat::Float32x3
        }) {
            return false;
        }

        let layouts: Vec<Option<VertexBufferLayout<'static>>> = vec![
            Some(vertex_layout),
            Some(Instance::vertex_buffer_layout_descriptor()),
            Some(Instance::previous_vertex_buffer_layout_descriptor()),
        ];

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::TaaMotionPipeline"),
            layout: Some(&self.pipeline_layout),
            vertex: VertexState {
                module: &self.shader,
                entry_point: Some("vs_main"),
                buffers: &layouts,
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &self.shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(ColorTargetState {
                        format: MOTION_UV_FORMAT,
                        blend: Some(BlendState::REPLACE),
                        write_mask: ColorWrites::ALL,
                    }),
                    Some(ColorTargetState {
                        format: MOTION_DEPTH_FORMAT,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    }),
                ],
                compilation_options: Default::default(),
            }),
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            primitive: PrimitiveState {
                topology: program.primitive_topology(),
                strip_index_format: None,
                front_face: program.front_face_order(),
                cull_mode: program.cull_mode(),
                unclipped_depth: false,
                polygon_mode: program.polygon_mode(),
                conservative: false,
            },
            cache: None,
            multisample: Default::default(),
            multiview_mask: None,
        });

        self.pipelines.insert(program_id, pipeline);
        true
    }

    /// Records the motion-vector pass for all opaque materials.
    ///
    /// `uv_view` and `distance_view` are cleared to their sentinel values
    /// first. Only fragments that match the already-populated scene depth pass
    /// the `LessEqual` depth test; alpha-masked cutouts whose depth was not
    /// written can still write a motion vector, but the TAA resolve rejects
    /// them because their distance disagrees with the historical depth.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &Device,
        encoder: &mut CommandEncoder,
        models: &[Arc<Model>],
        cull: Option<&CullResources>,
        depth_view: &TextureView,
        uv_view: &TextureView,
        distance_view: &TextureView,
        camera_position: Option<Point3<f32>>,
    ) {
        let mut draws: Vec<(usize, usize, f32)> = Vec::new();
        for (model_index, model) in models.iter().enumerate() {
            let distance = match (model.instance_center(), camera_position) {
                (Some(center), Some(camera)) => (center - camera).magnitude2(),
                _ => 0.0,
            };
            for (material_index, material) in model.materials().iter().enumerate() {
                if material.render_queue() == RenderQueue::Opaque {
                    draws.push((model_index, material_index, distance));
                }
            }
        }
        // Front-to-back matches the forward model pass and keeps coplanar
        // writes deterministic.
        draws.sort_by(|a, b| a.2.total_cmp(&b.2));

        let mut draw_pipelines: Vec<(usize, u64)> = Vec::with_capacity(draws.len());
        for (model_index, material_index, _) in draws {
            let material = &models[model_index].materials()[material_index];
            if self.ensure_pipeline(device, material) {
                draw_pipelines.push((model_index, material.program().id()));
            }
        }

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::TaaMotion"),
            color_attachments: &[
                Some(RenderPassColorAttachment {
                    view: uv_view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: distance_view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color {
                            r: -1.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        pass.set_bind_group(0, &self.bind_group, &[]);

        for (model_index, program_id) in draw_pipelines {
            let model = &models[model_index];
            let Some(pipeline) = self.pipelines.get(&program_id) else {
                continue;
            };
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, model.vertex_buffer().slice(..));
            pass.set_index_buffer(model.mesh().index_buffer().slice(..), IndexFormat::Uint32);

            if let Some(cr) = cull {
                let byte_off = cr.model_first_instance(model_index) as u64 * 64;
                pass.set_vertex_buffer(1, cr.filtered_instance_buffer().slice(byte_off..));
                pass.set_vertex_buffer(2, cr.filtered_previous_instance_buffer().slice(byte_off..));
                pass.draw_indexed(
                    0..model.mesh().index_count(),
                    0,
                    0..cr.visible_count(model_index),
                );
            } else {
                pass.set_vertex_buffer(1, model.instance_buffer().slice(..));
                pass.set_vertex_buffer(2, model.previous_instance_buffer().slice(..));
                pass.draw_indexed(0..model.mesh().index_count(), 0, 0..model.instance_count());
            }
        }
    }

    /// Number of cached per-material motion pipelines. Used by tests.
    #[cfg(test)]
    pub fn pipeline_count(&self) -> usize {
        self.pipelines.len()
    }
}

fn push_matrix(data: &mut Vec<u8>, matrix: &Matrix4<f32>) {
    for column in [matrix.x, matrix.y, matrix.z, matrix.w] {
        for value in [column.x, column.y, column.z, column.w] {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
}

fn push_point(data: &mut Vec<u8>, point: Point3<f32>) {
    data.extend_from_slice(&point.x.to_le_bytes());
    data.extend_from_slice(&point.y.to_le_bytes());
    data.extend_from_slice(&point.z.to_le_bytes());
    data.extend_from_slice(&0.0f32.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_wgsl_source_is_valid() {
        let module = wgpu::naga::front::wgsl::parse_str(MOTION_WGSL)
            .unwrap_or_else(|error| panic!("motion shader failed to parse: {error:?}"));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("motion shader failed validation: {error:?}"));
    }

    #[test]
    fn motion_target_creates_on_noop_backend() {
        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let _motion = MotionTarget::new(&device);
        assert_eq!(MOTION_PARAMS_BYTES, 144);
    }

    #[test]
    fn motion_pipeline_is_cached_per_material_program() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let material = MaterialShader::from_descriptor(
            &ignit_material_shader::MaterialShaderDescriptor::default(),
            Some(TextureFormat::Rgba16Float),
            &device,
            &queue,
        )
        .expect("default material");
        let mut motion = MotionTarget::new(&device);

        assert!(motion.ensure_pipeline(&device, &material));
        assert_eq!(motion.pipeline_count(), 1);
        assert!(motion.ensure_pipeline(&device, &material));
        assert_eq!(motion.pipeline_count(), 1);
    }
}
