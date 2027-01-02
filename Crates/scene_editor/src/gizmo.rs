//! GPU overlay for the scene editor transform gizmo, trigger volumes, source
//! marker billboards, and selection outlines.
//!
//! [`SceneViewport`](crate::SceneViewport) publishes world-space gizmo line
//! segments through [`SceneGizmoLines`] and source overlay data through the
//! crate-internal `SceneSourceOverlay` resource. Selection silhouettes are
//! published through the crate-internal selection outline resource as
//! screen-space mesh silhouette edges and drawn as thin accent lines over the
//! selected model. This module's [`LayerRenderer`] expands each line segment
//! into a screen-space anti-aliased ribbon and draws small camera-facing icon
//! billboards for lights and audio sources on top of the scene. Line geometry
//! avoids the distorted dot-node gizmo that UI rectangles produced and keeps
//! rotation rings smooth at any size.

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

use crate::markers::SceneSourceOverlay;

/// Width of transform gizmo lines in logical pixels.
const GIZMO_LINE_WIDTH_PX: f32 = 3.2;
/// Width of thin trigger-volume outline lines in logical pixels.
const SOURCE_LINE_WIDTH_PX: f32 = 1.3;
/// Width of the selected-object outline in logical pixels.
const SELECTION_OUTLINE_WIDTH_PX: f32 = 2.6;
/// Screen-space size of source marker icon billboards in logical pixels.
const SOURCE_MARKER_SIZE_PX: f32 = 28.0;
/// Maximum number of line segments uploaded for one transform gizmo frame.
const MAX_GIZMO_SEGMENTS: usize = 2048;
/// Maximum number of line segments uploaded for trigger-volume outlines.
const MAX_SOURCE_SEGMENTS: usize = 2048;
/// Maximum number of source marker billboards uploaded per frame.
const MAX_SOURCE_MARKERS: usize = 256;
/// Maximum number of selection-silhouette segments uploaded per frame.
pub(crate) const MAX_SELECTION_OUTLINE_SEGMENTS: usize = 8192;

/// One line segment uploaded to the ribbon shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct GizmoSegment {
    start: [f32; 3],
    end: [f32; 3],
    color: [f32; 3],
}

/// One icon billboard uploaded to the source marker shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct MarkerInstance {
    position: [f32; 3],
    /// RGB display color and numeric marker kind.
    color_kind: [f32; 4],
}

/// Per-frame viewport dimensions and stroke widths for the overlay shaders.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct GizmoParams {
    viewport_px: [f32; 2],
    line_width_px: f32,
    marker_size_px: f32,
}

/// One screen-space selection outline line segment uploaded to the overlay.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct SelectionOutlineInstance {
    /// Start point in normalized viewport-local coordinates.
    start: [f32; 2],
    /// End point in normalized viewport-local coordinates.
    end: [f32; 2],
    /// RGB outline color.
    color: [f32; 3],
}

/// Accent silhouette edges published for selected scene objects.
///
/// Each segment uses normalized viewport-local coordinates
/// `[x0, y0, x1, y1]`. Mesh selections publish their front/back-facing
/// silhouette edges projected to the viewport; lights publish a small screen
/// ring around their projected position. The viewport clears the list when the
/// selection is empty or the editor hides.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneSelectionOutline {
    /// Normalized viewport-local line segments `[x0, y0, x1, y1]`.
    pub segments: Vec<[f32; 4]>,
    /// RGB outline color resolved from the active UI theme accent.
    pub color: [f32; 3],
}

impl Default for SceneSelectionOutline {
    fn default() -> Self {
        Self {
            segments: Vec::new(),
            color: [1.0, 0.56, 0.03],
        }
    }
}

/// Screen-space line segments published by 2D editors and overlays.
///
/// Each segment is `[x0, y0, x1, y1, r, g, b]` in normalized viewport-local
/// coordinates (`0..1` across the active viewport). The overlay renders them
/// with the same anti-aliased ribbon pipeline as selection outlines.
#[derive(Clone, Debug, Default)]
pub struct SceneScreenLines {
    /// Accumulated screen-space line segments for the current frame.
    pub segments: Vec<[f32; 7]>,
}

impl SceneScreenLines {
    /// Replaces the published segments.
    pub fn set(&mut self, segments: Vec<[f32; 7]>) {
        self.segments = segments;
    }

    /// Clears the published segments.
    pub fn clear(&mut self) {
        self.segments.clear();
    }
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
    marker_size_px: f32,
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

const SELECTION_OUTLINE_SHADER_SRC: &str = r#"
struct GizmoParams {
    viewport_px: vec2<f32>,
    line_width_px: f32,
    marker_size_px: f32,
};

@group(0) @binding(1) var<uniform> params: GizmoParams;

struct SelectionInput {
    @location(0) start: vec2<f32>,
    @location(1) end: vec2<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) segment_len: f32,
};

@vertex
fn vs_main(input: SelectionInput, @builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex_index];
    let viewport = max(params.viewport_px, vec2<f32>(1.0, 1.0));
    let start_px = input.start * viewport;
    let end_px = input.end * viewport;
    let delta = end_px - start_px;
    let length_px = length(delta);
    var output: VertexOutput;
    output.color = input.color;
    output.segment_len = length_px;
    output.local = vec2<f32>(0.0);
    if (length_px < 0.001) {
        output.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return output;
    }
    let dir = delta / length_px;
    let perp = vec2<f32>(-dir.y, dir.x);
    let half_width = params.line_width_px * 0.5;
    let extent = half_width + 0.75;
    let along = select(-extent, length_px + extent, corner.y > 0.5);
    let across = corner.x * extent;
    let pixel = start_px + dir * along + perp * across;
    output.clip_position = vec4<f32>(
        pixel.x / viewport.x * 2.0 - 1.0,
        1.0 - pixel.y / viewport.y * 2.0,
        0.0,
        1.0,
    );
    output.local = vec2<f32>(along, across);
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
    return vec4<f32>(input.color, coverage * 0.95);
}
"#;

const SOURCE_MARKER_SHADER_SRC: &str = include_str!("source_marker.wgsl");

/// Registers the editor gizmo and source marker overlays when GPU resources are
/// available.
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
    marker_pipeline: wgpu::RenderPipeline,
    selection_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    vertex_buffer: wgpu::Buffer,
    source_vertex_buffer: wgpu::Buffer,
    marker_buffer: wgpu::Buffer,
    selection_buffer: wgpu::Buffer,
    params_buffer: wgpu::Buffer,
    source_params_buffer: wgpu::Buffer,
    selection_params_buffer: wgpu::Buffer,
}

fn overlay_blend_state() -> BlendState {
    BlendState {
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
    }
}

fn overlay_primitive_state() -> PrimitiveState {
    PrimitiveState {
        topology: PrimitiveTopology::TriangleList,
        strip_index_format: None,
        front_face: wgpu::FrontFace::Ccw,
        cull_mode: None,
        unclipped_depth: false,
        polygon_mode: wgpu::PolygonMode::Fill,
        conservative: false,
    }
}

impl SceneGizmoOverlay {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Scene Gizmo Shader"),
            source: ShaderSource::Wgsl(GIZMO_SHADER_SRC.into()),
        });
        let marker_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Scene Source Marker Shader"),
            source: ShaderSource::Wgsl(SOURCE_MARKER_SHADER_SRC.into()),
        });
        let selection_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Scene Selection Outline Shader"),
            source: ShaderSource::Wgsl(SELECTION_OUTLINE_SHADER_SRC.into()),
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
        let marker_layout = VertexBufferLayout {
            array_stride: std::mem::size_of::<MarkerInstance>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &[
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                VertexAttribute {
                    format: VertexFormat::Float32x4,
                    offset: 12,
                    shader_location: 1,
                },
            ],
        };
        let selection_layout = VertexBufferLayout {
            array_stride: std::mem::size_of::<SelectionOutlineInstance>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &[
                VertexAttribute {
                    format: VertexFormat::Float32x2,
                    offset: 0,
                    shader_location: 0,
                },
                VertexAttribute {
                    format: VertexFormat::Float32x2,
                    offset: 8,
                    shader_location: 1,
                },
                VertexAttribute {
                    format: VertexFormat::Float32x3,
                    offset: 16,
                    shader_location: 2,
                },
            ],
        };
        let color_target = Some(ColorTargetState {
            format,
            blend: Some(overlay_blend_state()),
            write_mask: ColorWrites::ALL,
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Scene Gizmo Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(segment_layout.clone())],
            },
            primitive: overlay_primitive_state(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: std::slice::from_ref(&color_target),
            }),
            multiview_mask: None,
            cache: None,
        });
        let marker_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Scene Source Marker Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &marker_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(marker_layout)],
            },
            primitive: overlay_primitive_state(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &marker_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: std::slice::from_ref(&color_target),
            }),
            multiview_mask: None,
            cache: None,
        });
        let selection_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Scene Selection Outline Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &selection_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(selection_layout)],
            },
            primitive: overlay_primitive_state(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &selection_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: std::slice::from_ref(&color_target),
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
        let source_vertex_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Trigger Segment Buffer"),
            size: (MAX_SOURCE_SEGMENTS * std::mem::size_of::<GizmoSegment>()) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let marker_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Source Marker Buffer"),
            size: (MAX_SOURCE_MARKERS * std::mem::size_of::<MarkerInstance>()) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let selection_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Selection Outline Buffer"),
            size: (MAX_SELECTION_OUTLINE_SEGMENTS * std::mem::size_of::<SelectionOutlineInstance>())
                as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Gizmo Params Buffer"),
            size: std::mem::size_of::<GizmoParams>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let source_params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Source Params Buffer"),
            size: std::mem::size_of::<GizmoParams>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let selection_params_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Selection Params Buffer"),
            size: std::mem::size_of::<GizmoParams>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            marker_pipeline,
            selection_pipeline,
            bind_group_layout,
            vertex_buffer,
            source_vertex_buffer,
            marker_buffer,
            selection_buffer,
            params_buffer,
            source_params_buffer,
            selection_params_buffer,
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

fn build_segments(lines: &[[f32; 6]], max_segments: usize) -> Vec<GizmoSegment> {
    let mut segments = Vec::with_capacity(lines.len() / 2);
    for pair in lines.as_chunks::<2>().0 {
        if segments.len() >= max_segments {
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
    segments
}

impl LayerRenderer for SceneGizmoOverlay {
    fn layer(&self) -> RenderLayer {
        RenderLayer::Debug
    }

    fn debug_name(&self) -> &str {
        "Scene Editor Overlay"
    }

    fn is_visible(&self, ecs: &World) -> bool {
        let gizmo_visible = ecs
            .get_resource::<SceneGizmoLines>()
            .is_some_and(|lines| !lines.lines.is_empty());
        let source_visible = ecs
            .get_resource::<SceneSourceOverlay>()
            .is_some_and(|overlay| !overlay.lines.is_empty() || !overlay.markers.is_empty());
        let selection_visible = ecs
            .get_resource::<SceneSelectionOutline>()
            .is_some_and(|outline| !outline.segments.is_empty());
        let screen_visible = ecs
            .get_resource::<SceneScreenLines>()
            .is_some_and(|lines| !lines.segments.is_empty());
        gizmo_visible || source_visible || selection_visible || screen_visible
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let segments = ctx
            .ecs
            .get_resource::<SceneGizmoLines>()
            .map(|lines| build_segments(&lines.lines, MAX_GIZMO_SEGMENTS))
            .unwrap_or_default();
        let source = ctx.ecs.get_resource::<SceneSourceOverlay>();
        let source_segments = source
            .as_ref()
            .map(|overlay| build_segments(&overlay.lines, MAX_SOURCE_SEGMENTS))
            .unwrap_or_default();
        let marker_instances: Vec<MarkerInstance> = source
            .as_ref()
            .map(|overlay| {
                overlay
                    .markers
                    .iter()
                    .take(MAX_SOURCE_MARKERS)
                    .map(|marker| MarkerInstance {
                        position: marker.position,
                        color_kind: [
                            marker.color[0],
                            marker.color[1],
                            marker.color[2],
                            marker.kind.code(),
                        ],
                    })
                    .collect()
            })
            .unwrap_or_default();
        let selection_outline = ctx.ecs.get_resource::<SceneSelectionOutline>();
        let screen_lines = ctx.ecs.get_resource::<SceneScreenLines>();
        let mut selection_instances: Vec<SelectionOutlineInstance> = selection_outline
            .map(|outline| {
                outline
                    .segments
                    .iter()
                    .take(MAX_SELECTION_OUTLINE_SEGMENTS)
                    .map(|segment| SelectionOutlineInstance {
                        start: [segment[0], segment[1]],
                        end: [segment[2], segment[3]],
                        color: outline.color,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(lines) = screen_lines {
            let remaining =
                MAX_SELECTION_OUTLINE_SEGMENTS.saturating_sub(selection_instances.len());
            selection_instances.extend(lines.segments.iter().take(remaining).map(|segment| {
                SelectionOutlineInstance {
                    start: [segment[0], segment[1]],
                    end: [segment[2], segment[3]],
                    color: [segment[4], segment[5], segment[6]],
                }
            }));
        }
        if segments.is_empty()
            && source_segments.is_empty()
            && marker_instances.is_empty()
            && selection_instances.is_empty()
        {
            return;
        }
        let Some(encoder) = ctx.encoder else {
            return;
        };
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
        let viewport_px = [viewport_width.max(1.0), viewport_height.max(1.0)];
        let params = GizmoParams {
            viewport_px,
            line_width_px: GIZMO_LINE_WIDTH_PX * scale,
            marker_size_px: 0.0,
        };
        let source_params = GizmoParams {
            viewport_px,
            line_width_px: SOURCE_LINE_WIDTH_PX * scale,
            marker_size_px: SOURCE_MARKER_SIZE_PX * scale,
        };
        let selection_params = GizmoParams {
            viewport_px,
            line_width_px: SELECTION_OUTLINE_WIDTH_PX * scale,
            marker_size_px: 0.0,
        };
        ctx.queue
            .write_buffer(&self.params_buffer, 0, bytes_of(&params));
        ctx.queue
            .write_buffer(&self.source_params_buffer, 0, bytes_of(&source_params));
        ctx.queue.write_buffer(
            &self.selection_params_buffer,
            0,
            bytes_of(&selection_params),
        );
        if !segments.is_empty() {
            ctx.queue
                .write_buffer(&self.vertex_buffer, 0, bytes_of_slice(&segments));
        }
        if !source_segments.is_empty() {
            ctx.queue.write_buffer(
                &self.source_vertex_buffer,
                0,
                bytes_of_slice(&source_segments),
            );
        }
        if !marker_instances.is_empty() {
            ctx.queue
                .write_buffer(&self.marker_buffer, 0, bytes_of_slice(&marker_instances));
        }
        if !selection_instances.is_empty() {
            ctx.queue.write_buffer(
                &self.selection_buffer,
                0,
                bytes_of_slice(&selection_instances),
            );
        }
        let source_bind_group =
            (!source_segments.is_empty() || !marker_instances.is_empty()).then(|| {
                ctx.device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Scene Source BindGroup"),
                    layout: &self.bind_group_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: ctx.camera_buffer.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: self.source_params_buffer.as_entire_binding(),
                        },
                    ],
                })
            });
        let gizmo_bind_group = (!segments.is_empty()).then(|| {
            ctx.device.create_bind_group(&BindGroupDescriptor {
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
            })
        });
        let selection_bind_group = (!selection_instances.is_empty()).then(|| {
            ctx.device.create_bind_group(&BindGroupDescriptor {
                label: Some("Scene Selection Outline BindGroup"),
                layout: &self.bind_group_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: ctx.camera_buffer.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: self.selection_params_buffer.as_entire_binding(),
                    },
                ],
            })
        });
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Scene Editor Overlay Pass"),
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
        if let Some(bind_group) = &source_bind_group
            && !source_segments.is_empty()
        {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(0, self.source_vertex_buffer.slice(..));
            pass.draw(0..6, 0..source_segments.len() as u32);
        }
        if let Some(bind_group) = &gizmo_bind_group {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            pass.draw(0..6, 0..segments.len() as u32);
        }
        if let Some(bind_group) = &source_bind_group
            && !marker_instances.is_empty()
        {
            pass.set_pipeline(&self.marker_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(0, self.marker_buffer.slice(..));
            pass.draw(0..6, 0..marker_instances.len() as u32);
        }
        if let Some(bind_group) = &selection_bind_group {
            pass.set_pipeline(&self.selection_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_vertex_buffer(0, self.selection_buffer.slice(..));
            pass.draw(0..6, 0..selection_instances.len() as u32);
        }
    }
}
