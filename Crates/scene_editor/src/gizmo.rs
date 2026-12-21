//! GPU line overlay for the scene editor transform gizmo.
//!
//! [`SceneViewport`](crate::SceneViewport) publishes world-space gizmo line
//! segments through [`SceneGizmoLines`]; this module's [`LayerRenderer`]
//! expands each segment into a screen-space anti-aliased ribbon on top of the
//! scene. Line geometry avoids the distorted dot-node gizmo that UI rectangles
//! produced and keeps rotation rings smooth at any size.

use ignit_app::{LayerRenderer, RenderLayer, RenderOverlayContext};
use ignit_ecs::World;
use ignit_ecs_bridge::{DeviceResource, SurfaceFormatResource, WindowScaleFactor};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor, BindGroupLayoutEntry,
    BindingType, BlendComponent, BlendFactor, BlendOperation, BlendState, BufferDescriptor,
    BufferUsages, ColorTargetState, ColorWrites, FragmentState, MultisampleState, Operations,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, ShaderModuleDescriptor, ShaderSource,
    ShaderStages, StoreOp, VertexAttribute, VertexBufferLayout, VertexFormat, VertexState,
    VertexStepMode,
};

/// Width of gizmo lines in logical pixels.
const GIZMO_LINE_WIDTH_PX: f32 = 3.2;
/// Maximum number of line segments uploaded for one gizmo frame.
const MAX_GIZMO_SEGMENTS: usize = 2048;

/// One line segment uploaded to the gizmo ribbon shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct GizmoSegment {
    start: [f32; 3],
    end: [f32; 3],
    color: [f32; 3],
}

/// Per-frame viewport dimensions and stroke width for the gizmo shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct GizmoParams {
    viewport_px: [f32; 2],
    line_width_px: f32,
    _pad: f32,
}

/// World-space line segments published by the scene viewport for the gizmo.
///
/// Each entry is `[x0, y0, z0, r, g, b]` for one endpoint; consecutive pairs
/// form line segments. The overlay expands them into screen-space ribbons so
/// line thickness is independent of the scene and edges stay anti-aliased.
#[derive(Clone, Debug, Default)]
pub struct SceneGizmoLines {
    /// Accumulated line vertices for the current frame.
    pub lines: Vec<[f32; 6]>,
}

impl SceneGizmoLines {
    /// Replaces the published lines.
    pub fn set(&mut self, lines: Vec<[f32; 6]>) {
        self.lines = lines;
    }

    /// Clears the published lines.
    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

const GIZMO_SHADER_SRC: &str = r#"
struct CameraUniform {
    position: vec3<f32>,
    view_projection_matrix: mat4x4<f32>,
    perspective_view_projection_matrix: mat4x4<f32>,
    view_projection_transposed: mat4x4<f32>,
    perspective_projection_invert: mat4x4<f32>,
    global_gamma: f32,
};

struct GizmoParams {
    viewport_px: vec2<f32>,
    line_width_px: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> params: GizmoParams;

struct VertexInput {
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) segment_len: f32,
};

@vertex
fn vs_main(input: VertexInput, @builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex_index];
    var output: VertexOutput;
    output.color = input.color;
    output.segment_len = 0.0;
    output.local = vec2<f32>(0.0);
    let clip0 = camera.perspective_view_projection_matrix * vec4<f32>(input.p0, 1.0);
    let clip1 = camera.perspective_view_projection_matrix * vec4<f32>(input.p1, 1.0);
    if (clip0.w <= 0.0001 || clip1.w <= 0.0001) {
        output.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return output;
    }
    let viewport = max(params.viewport_px, vec2<f32>(1.0, 1.0));
    let s0 = (clip0.xy / clip0.w) * viewport * 0.5;
    let s1 = (clip1.xy / clip1.w) * viewport * 0.5;
    let delta = s1 - s0;
    let length_px = length(delta);
    if (length_px < 0.001) {
        output.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return output;
    }
    let dir = delta / length_px;
    let perp = vec2<f32>(-dir.y, dir.x);
    let half_width = params.line_width_px * 0.5;
    let extent = half_width + 1.0;
    let along = select(-extent, length_px + extent, corner.y > 0.5);
    let across = corner.x * extent;
    let pixel = s0 + dir * along + perp * across;
    output.clip_position = vec4<f32>(pixel / (viewport * 0.5), 0.0, 1.0);
    output.local = vec2<f32>(along, across);
    output.segment_len = length_px;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let clamped = clamp(input.local.x, 0.0, input.segment_len);
    let dist = length(input.local - vec2<f32>(clamped, 0.0));
    let half_width = params.line_width_px * 0.5;
    let coverage = clamp(half_width + 0.5 - dist, 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }
    return vec4<f32>(input.color, coverage);
}
"#;

/// Registers the editor gizmo overlay when GPU resources are available.
///
/// Both the standalone scene editor and the unified editor app call this from
/// their [`Module::register_overlays`](ignit_app::Module::register_overlays)
/// implementation. It is a no-op when the device resource is missing.
pub fn register_scene_gizmo_overlay(
    ecs: &mut World,
    layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
) {
    let Some(device) = ecs.get_resource::<DeviceResource>() else {
        log::warn!("scene editor gizmo overlay: no DeviceResource, skipping registration");
        return;
    };
    let format = ecs
        .get_resource::<SurfaceFormatResource>()
        .map(|resource| resource.0)
        .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);
    layer_renderers.push(Box::new(SceneGizmoOverlay::new(&device.0, format)));
}

struct SceneGizmoOverlay {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    vertex_buffer: wgpu::Buffer,
    params_buffer: wgpu::Buffer,
}

impl SceneGizmoOverlay {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Scene Gizmo Shader"),
            source: ShaderSource::Wgsl(GIZMO_SHADER_SRC.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Scene Gizmo BindGroup Layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX,
                    ty: BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Scene Gizmo Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let segment_layout = VertexBufferLayout {
            array_stride: std::mem::size_of::<GizmoSegment>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &[
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 12,
                    shader_location: 1,
                },
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 24,
                    shader_location: 2,
                },
            ],
        };
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Scene Gizmo Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(segment_layout)],
            },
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
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState {
                        color: BlendComponent {
                            src_factor: BlendFactor::SrcAlpha,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                        alpha: BlendComponent {
                            src_factor: BlendFactor::Zero,
                            dst_factor: BlendFactor::One,
                            operation: BlendOperation::Add,
                        },
                    }),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let vertex_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Gizmo Segment Buffer"),
            size: (MAX_GIZMO_SEGMENTS * std::mem::size_of::<GizmoSegment>()) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Gizmo Params Buffer"),
            size: std::mem::size_of::<GizmoParams>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bind_group_layout,
            vertex_buffer,
            params_buffer,
        }
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    // SAFETY: `value` is a live shared reference valid for the returned slice;
    // all gizmo buffer structs are plain `#[repr(C)]` floats with no padding
    // holes that could hold uninitialised bytes.
    unsafe {
        std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
    }
}

fn bytes_of_slice<T>(values: &[T]) -> &[u8] {
    // SAFETY: the slice points to readable `T` values; plain float structs.
    unsafe {
        std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values))
    }
}

impl LayerRenderer for SceneGizmoOverlay {
    fn layer(&self) -> RenderLayer {
        RenderLayer::Debug
    }

    fn debug_name(&self) -> &str {
        "Scene Transform Gizmo"
    }

    fn is_visible(&self, ecs: &World) -> bool {
        ecs.get_resource::<SceneGizmoLines>()
            .is_some_and(|lines| !lines.lines.is_empty())
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(lines) = ctx.ecs.get_resource::<SceneGizmoLines>() else {
            return;
        };
        if lines.lines.is_empty() {
            return;
        }
        let Some(encoder) = ctx.encoder else {
            return;
        };
        let mut segments = Vec::with_capacity(lines.lines.len() / 2);
        for pair in lines.lines.as_chunks::<2>().0 {
            if segments.len() >= MAX_GIZMO_SEGMENTS {
                break;
            }
            let start = pair[0];
            let end = pair[1];
            segments.push(GizmoSegment {
                start: [start[0], start[1], start[2]],
                end: [end[0], end[1], end[2]],
                color: [start[3], start[4], start[5]],
            });
        }
        if segments.is_empty() {
            return;
        }
        let (viewport_width, viewport_height) = match ctx.scene_viewport.filter(|v| !v.is_empty()) {
            Some(viewport) => (viewport.width as f32, viewport.height as f32),
            None => (ctx.screen_size.0.max(1.0), ctx.screen_size.1.max(1.0)),
        };
        let scale = ctx
            .ecs
            .get_resource::<WindowScaleFactor>()
            .map(|factor| factor.0 as f32)
            .unwrap_or(1.0)
            .max(0.25);
        let params = GizmoParams {
            viewport_px: [viewport_width.max(1.0), viewport_height.max(1.0)],
            line_width_px: GIZMO_LINE_WIDTH_PX * scale,
            _pad: 0.0,
        };
        ctx.queue
            .write_buffer(&self.params_buffer, 0, bytes_of(&params));
        ctx.queue
            .write_buffer(&self.vertex_buffer, 0, bytes_of_slice(&segments));
        let bind_group = ctx.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Scene Gizmo BindGroup"),
            layout: &self.bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: ctx.camera_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: self.params_buffer.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Scene Transform Gizmo Pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: ctx.target_view,
                resolve_target: None,
                ops: Operations {
                    load: wgpu::LoadOp::Load,
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        RenderOverlayContext::apply_viewport(&mut pass, ctx.scene_viewport);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..6, 0..segments.len() as u32);
    }
}
