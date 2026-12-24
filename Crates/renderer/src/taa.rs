//! Temporal anti-aliasing resolve pass.
//!
//! The scene is rendered with a per-frame subpixel camera jitter (applied by
//! the renderer through [`ignit_camera::Camera::set_view_projection_jitter`]).
//! This module owns the ping-pong HDR color and depth history and records the
//! resolve pass. The resolve output is written back into the history texture,
//! which is also the tonemap input.
//!
//! There is no longer a camera-only reprojection limitation: a dedicated
//! motion pass renders per-object previous-frame UVs and distances from each
//! model's previous instance transform, and this resolve reprojects moving
//! geometry with those vectors. Pixels without motion data (and geometry whose
//! material cannot build the motion pipeline) fall back to the camera-only
//! depth reprojection path.

use cgmath::{InnerSpace, Matrix4, Point3, SquareMatrix, Vector2, Vector3};
use wgpu::{
    BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType,
    BlendState, BufferBindingType, ColorTargetState, ColorWrites, Device, FragmentState,
    PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, ShaderModuleDescriptor,
    ShaderSource, ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDimension, VertexState,
};

use crate::motion::MotionTarget;

const TAA_WGSL: &str = include_str!("taa.wgsl");

/// History depth format. Mirrors the scene depth into a storage-friendly
/// texture for the next frame's disocclusion test.
const HISTORY_DEPTH_FORMAT: TextureFormat = TextureFormat::R32Float;

/// Number of floats in the resolve uniform buffer: four matrices, two padded
/// points, and the settings vector.
const PARAMS_FLOATS: usize = 16 + 16 + 16 + 16 + 4 + 4 + 4;
const PARAMS_BYTES: usize = PARAMS_FLOATS * 4;

/// Weight of the new frame when the history is valid.
const CURRENT_FRAME_WEIGHT: f32 = 0.1;
/// Relative world-space distance above which history is rejected.
const DEPTH_TOLERANCE: f32 = 0.05;

/// Ping-pong temporal history and the resolve pipeline.
pub struct TaaTarget {
    pipeline: RenderPipeline,
    bind_group_layout: BindGroupLayout,
    params_buffer: wgpu::Buffer,
    motion: MotionTarget,
    history: [TextureView; 2],
    depth_history: [TextureView; 2],
    current: usize,
    width: u32,
    height: u32,
    format: TextureFormat,
    history_valid: bool,
    previous_view_projection: Matrix4<f32>,
    previous_camera_position: Point3<f32>,
    sample_index: u32,
    current_jitter: Vector2<f32>,
    previous_jitter: Vector2<f32>,
}

impl TaaTarget {
    pub fn new(device: &Device, width: u32, height: u32, format: TextureFormat) -> Self {
        let width = width.max(1);
        let height = height.max(1);

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::TaaShader"),
            source: ShaderSource::Wgsl(TAA_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::TaaBindGroupLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 5,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 6,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::TaaPipelineLayout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::TaaPipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(ColorTargetState {
                        format,
                        blend: Some(BlendState::REPLACE),
                        write_mask: ColorWrites::ALL,
                    }),
                    Some(ColorTargetState {
                        format: HISTORY_DEPTH_FORMAT,
                        blend: None,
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

        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::TaaParams"),
            size: PARAMS_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let create_color = |label: &'static str| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let create_depth = |label: &'static str| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: HISTORY_DEPTH_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };

        Self {
            pipeline,
            bind_group_layout,
            params_buffer,
            motion: MotionTarget::new(device),
            history: [
                create_color("Ignit::TaaHistory0"),
                create_color("Ignit::TaaHistory1"),
            ],
            depth_history: [
                create_depth("Ignit::TaaDepthHistory0"),
                create_depth("Ignit::TaaDepthHistory1"),
            ],
            current: 0,
            width,
            height,
            format,
            history_valid: false,
            previous_view_projection: Matrix4::from_scale(1.0),
            previous_camera_position: Point3::new(0.0, 0.0, 0.0),
            sample_index: 0,
            current_jitter: Vector2::new(0.0, 0.0),
            previous_jitter: Vector2::new(0.0, 0.0),
        }
    }

    /// The history texture holding the current frame's resolved color.
    ///
    /// This is the tonemap input for this frame. It becomes the history read
    /// by the next frame after [`Self::complete_frame`].
    pub fn output(&self) -> &TextureView {
        &self.history[self.current]
    }

    /// The previous frame's resolved color, used for reprojection this frame.
    pub fn history_view(&self) -> &TextureView {
        &self.history[1 - self.current]
    }

    /// Reallocates the history textures after a resize.
    pub fn resize(&mut self, device: &Device, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == (self.width, self.height) {
            return;
        }

        let format = self.format;
        let create_color = |label: &'static str| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let create_depth = |label: &'static str| {
            device
                .create_texture(&TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: HISTORY_DEPTH_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };

        self.history = [
            create_color("Ignit::TaaHistory0"),
            create_color("Ignit::TaaHistory1"),
        ];
        self.depth_history = [
            create_depth("Ignit::TaaDepthHistory0"),
            create_depth("Ignit::TaaDepthHistory1"),
        ];
        self.width = width;
        self.height = height;
        self.current = 0;
        self.reset_history();
    }

    /// Invalidates the accumulated history without reallocating textures.
    pub fn reset_history(&mut self) {
        self.history_valid = false;
        self.sample_index = 0;
    }

    /// Advances the jitter sequence and returns this frame's NDC offset.
    ///
    /// The offset is a half-pixel Halton sequence in the range
    /// `[-0.5, 0.5]` pixels, converted to normalized device coordinates.
    pub fn next_jitter(&mut self, resolution: Vector2<u32>) -> Vector2<f32> {
        let index = self.sample_index + 1;
        self.sample_index = self.sample_index.wrapping_add(1);

        let x = halton(index, 2) - 0.5;
        let y = halton(index, 3) - 0.5;
        let jitter = Vector2::new(
            2.0 * x / resolution.x.max(1) as f32,
            2.0 * y / resolution.y.max(1) as f32,
        );
        self.current_jitter = jitter;
        jitter
    }

    /// Writes this frame's resolve and motion uniforms and decides whether the
    /// history is valid.
    ///
    /// Returns `true` when the previous frame's history was used. A camera cut
    /// or a large view-projection change invalidates the history and restarts
    /// the jitter sequence.
    pub fn prepare(
        &mut self,
        queue: &Queue,
        view_projection: Matrix4<f32>,
        camera_position: Point3<f32>,
    ) -> bool {
        let mut valid = self.history_valid;
        if valid && self.camera_discontinuity(&view_projection, camera_position) {
            valid = false;
            self.sample_index = 0;
        }

        let current_jittered = jittered_view_projection(&view_projection, self.current_jitter);
        let previous_jittered =
            jittered_view_projection(&self.previous_view_projection, self.previous_jitter);
        self.motion.write_params(
            queue,
            current_jittered,
            previous_jittered,
            self.previous_camera_position,
        );

        let inverse_view_projection = view_projection.invert().unwrap_or(Matrix4::from_scale(1.0));
        let inverse_previous_view_projection = self
            .previous_view_projection
            .invert()
            .unwrap_or(Matrix4::from_scale(1.0));
        let inverse_previous_jittered_view_projection = previous_jittered
            .invert()
            .unwrap_or(Matrix4::from_scale(1.0));
        let mut data = Vec::with_capacity(PARAMS_BYTES);
        push_matrix(&mut data, &inverse_view_projection);
        push_matrix(&mut data, &inverse_previous_view_projection);
        push_matrix(&mut data, &inverse_previous_jittered_view_projection);
        push_matrix(&mut data, &self.previous_view_projection);
        push_point(&mut data, camera_position);
        push_point(&mut data, self.previous_camera_position);
        for value in [
            if valid { 1.0 } else { 0.0 },
            DEPTH_TOLERANCE,
            CURRENT_FRAME_WEIGHT,
            1.0,
        ] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        queue.write_buffer(&self.params_buffer, 0, &data);

        valid
    }

    /// Updates the history state after a frame has been recorded.
    pub fn complete_frame(&mut self, view_projection: Matrix4<f32>, camera_position: Point3<f32>) {
        self.previous_view_projection = view_projection;
        self.previous_camera_position = camera_position;
        self.previous_jitter = self.current_jitter;
        self.history_valid = true;
        self.current = 1 - self.current;
    }

    /// Records the resolve pass into `current_color` / `current_depth`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        current_color: &TextureView,
        current_depth: &TextureView,
        motion_uv: &TextureView,
        motion_distance: &TextureView,
    ) {
        let previous = 1 - self.current;
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Ignit::TaaBindGroup"),
            layout: &self.bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(current_color),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(current_depth),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.history[previous]),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.depth_history[previous]),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Buffer(
                        self.params_buffer.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(motion_uv),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(motion_distance),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::Taa"),
            color_attachments: &[
                Some(RenderPassColorAttachment {
                    view: &self.history[self.current],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &self.depth_history[self.current],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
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

        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Records the per-object motion-vector pass that feeds this resolve.
    #[allow(clippy::too_many_arguments)]
    pub fn record_motion(
        &mut self,
        device: &Device,
        encoder: &mut wgpu::CommandEncoder,
        models: &[std::sync::Arc<ignit_model::Model>],
        cull: Option<&ignit_cull::CullResources>,
        depth_view: &TextureView,
        motion_uv: &TextureView,
        motion_distance: &TextureView,
        camera_position: Option<Point3<f32>>,
    ) {
        self.motion.record(
            device,
            encoder,
            models,
            cull,
            depth_view,
            motion_uv,
            motion_distance,
            camera_position,
        );
    }

    fn camera_discontinuity(
        &self,
        view_projection: &Matrix4<f32>,
        camera_position: Point3<f32>,
    ) -> bool {
        let position_delta = (camera_position - self.previous_camera_position).magnitude();
        if position_delta > 1.0 {
            return true;
        }

        let mut max_delta: f32 = 0.0;
        for column in 0..4 {
            for row in 0..4 {
                let delta = (view_projection[column][row]
                    - self.previous_view_projection[column][row])
                    .abs();
                max_delta = max_delta.max(delta);
            }
        }

        max_delta > 0.75
    }
}

/// Clip-space view-projection with a subpixel jitter translation applied.
///
/// Matches [`ignit_camera::Camera::view_projection_with_jitter`].
fn jittered_view_projection(view_projection: &Matrix4<f32>, jitter: Vector2<f32>) -> Matrix4<f32> {
    let offset = Matrix4::from_translation(Vector3::new(jitter.x, jitter.y, 0.0));
    offset * *view_projection
}

/// Radical-inverse Halton sequence value in `[0, 1)`.
fn halton(mut index: u32, base: u32) -> f32 {
    let mut result = 0.0;
    let mut fraction = 1.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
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
    fn taa_wgsl_source_is_valid() {
        let module = wgpu::naga::front::wgsl::parse_str(TAA_WGSL)
            .unwrap_or_else(|error| panic!("TAA shader failed to parse: {error:?}"));
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("TAA shader failed validation: {error:?}"));
    }

    #[test]
    fn taa_pipeline_creates_and_validates_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let _taa = TaaTarget::new(&device, 320, 180, TextureFormat::Rgba16Float);
        let _ = &queue;
    }

    #[test]
    fn jitter_is_bounded_and_deterministic() {
        let resolution = Vector2::new(1920u32, 1080u32);
        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut first = TaaTarget::new(&device, 1, 1, TextureFormat::Rgba16Float);
        let first_jitter = first.next_jitter(resolution);

        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut second = TaaTarget::new(&device, 1, 1, TextureFormat::Rgba16Float);
        let second_jitter = second.next_jitter(resolution);

        assert_eq!(first_jitter, second_jitter);
        assert!(first_jitter.x.abs() <= 1.0 / 1920.0);
        assert!(first_jitter.y.abs() <= 1.0 / 1080.0);
    }

    #[test]
    fn reset_restarts_the_jitter_sequence() {
        let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut taa = TaaTarget::new(&device, 320, 180, TextureFormat::Rgba16Float);
        let resolution = Vector2::new(320u32, 180u32);
        let first = taa.next_jitter(resolution);
        let _ = taa.next_jitter(resolution);
        taa.reset_history();
        let after_reset = taa.next_jitter(resolution);
        assert_eq!(first, after_reset);
    }

    #[test]
    fn jittered_view_projection_translates_clip_space() {
        let view_projection = Matrix4::from_scale(1.0);
        let jitter = Vector2::new(0.25, -0.5);
        let jittered = jittered_view_projection(&view_projection, jitter);
        let origin = jittered * cgmath::Vector4::new(0.0, 0.0, 0.0, 1.0);
        assert_eq!(origin.x, 0.25);
        assert_eq!(origin.y, -0.5);
    }

    #[test]
    fn camera_cut_and_resize_invalidate_history() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut taa = TaaTarget::new(&device, 320, 180, TextureFormat::Rgba16Float);
        let view_projection = Matrix4::from_scale(1.0);
        let position = Point3::new(0.0, 0.0, 0.0);

        // Fresh targets have no history.
        assert!(!taa.prepare(&queue, view_projection, position));
        taa.complete_frame(view_projection, position);

        // A static camera reuses the history.
        assert!(taa.prepare(&queue, view_projection, position));
        taa.complete_frame(view_projection, position);

        // A large position jump is treated as a camera cut.
        assert!(!taa.prepare(&queue, view_projection, Point3::new(10.0, 0.0, 0.0)));
        taa.complete_frame(view_projection, Point3::new(10.0, 0.0, 0.0));
        assert!(taa.prepare(&queue, view_projection, Point3::new(10.0, 0.0, 0.0)));
        taa.complete_frame(view_projection, Point3::new(10.0, 0.0, 0.0));

        // Resizing drops the accumulated history.
        taa.resize(&device, 160, 90);
        assert!(!taa.prepare(&queue, view_projection, Point3::new(10.0, 0.0, 0.0)));
    }

    #[test]
    fn motion_target_is_created_with_the_resolve_target() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut taa = TaaTarget::new(&device, 320, 180, TextureFormat::Rgba16Float);
        let resolution = Vector2::new(320u32, 180u32);
        let view_projection = Matrix4::from_scale(1.0);
        let position = Point3::new(0.0, 0.0, 0.0);

        let first_jitter = taa.next_jitter(resolution);
        assert!(!taa.prepare(&queue, view_projection, position));
        taa.complete_frame(view_projection, position);
        assert_eq!(taa.previous_jitter, first_jitter);

        let second_jitter = taa.next_jitter(resolution);
        assert_ne!(first_jitter, second_jitter);
        // prepare() writes the motion uniforms from the previous frame's
        // jitter; the current jitter only becomes history at complete_frame().
        assert!(taa.prepare(&queue, view_projection, position));
        assert_eq!(taa.previous_jitter, first_jitter);
        taa.complete_frame(view_projection, position);
        assert_eq!(taa.previous_jitter, second_jitter);
    }
}
