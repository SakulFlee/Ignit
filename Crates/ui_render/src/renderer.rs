//! Batched wgpu renderer for `ignit_ui::UiDrawList`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use ignit_app::{LayerRenderer, OverlaySubmission, RenderLayer, RenderOverlayContext};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{DebugViewAtlas, SceneTargetSurface};
use ignit_texture::{
    FilterMode as LoadedFilterMode, Texture as LoadedTexture,
    TextureDescriptor as LoadedTextureDescriptor, TextureSize as LoadedTextureSize,
};
use ignit_ui::{
    DEBUG_VIEW_ATLAS_TEXTURE, SCENE_VIEWPORT_TEXTURE, UiComputed, UiDebugSettings, UiDrawCommand,
    UiDrawList, UiDropdownExtras, UiEmbeddedTexture, UiEmbeddedTextures, UiFocusState, UiImage,
    UiInteraction, UiNode, UiPoint, UiRect, UiResolvedTextStyle, UiTextStyle, UiView, UiWidget,
    UiWidgetSpec,
};
use ignit_ui_text::{GlyphAtlas, TextEngine};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBindingType,
    BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites, CommandEncoder, Device,
    Extent3d, FragmentState, LoadOp, MultisampleState, Operations, Origin3d,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp,
    TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexState, VertexStepMode,
};

/// A single vertex of a rasterized UI quad.
///
/// Six vertices form one quad. The GPU layout matches the `VertexIn` structure
/// of the UI shader and is described by the render pipeline's vertex buffer
/// layout.
///
/// ```
/// use ignit_ui_render::UiVertex;
///
/// let vertex = UiVertex {
///     position: [32.0, 16.0],
///     color: [0.9, 0.9, 0.9, 1.0],
///     uv: [0.0, 0.0],
///     params: [4.0, 0.0, 64.0, 32.0],
///     aux: [0.0, 0.0],
/// };
/// assert_eq!(std::mem::size_of_val(&vertex), 56);
/// ```
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct UiVertex {
    /// Screen-space position in physical pixels; the vertex shader converts it
    /// to normalized device coordinates using the target size.
    pub position: [f32; 2],
    /// Straight-alpha RGBA color used as the base tint for the fragment.
    pub color: [f32; 4],
    /// Normalized texture coordinates for the quad corners.
    pub uv: [f32; 2],
    /// Shape parameters: `[radius, mode, width, height]`.
    ///
    /// `radius` is the corner radius in pixels, `width` and `height` are the
    /// quad size used to evaluate the rounded-rectangle distance field, and
    /// `mode` selects the fragment path: `0` filled rounded rectangle, `1`
    /// glyph atlas coverage, `2` textured image, `3` rounded border, and `4`
    /// blurred shadow.
    pub params: [f32; 4],
    /// Mode-specific extras: `aux[0]` is the border width for mode `3` or the
    /// blur radius for mode `4`.
    pub aux: [f32; 2],
}

/// Identifies the texture bound for a [`UiBatch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiTextureRef {
    /// The internal 1x1 white texture used by procedural shape modes and as the
    /// fallback for unresolved image names.
    White,
    /// A page of the glyph coverage atlas, indexed by page number.
    Atlas(usize),
    /// A registered image texture, referenced by the id returned from
    /// [`UiRenderer::register_texture`].
    Image(u64),
}

/// A contiguous range of vertices drawn with one texture, shader mode, and
/// scissor rectangle.
///
/// Consecutive quads are merged into the same batch while their mode, texture,
/// and clip rectangle match.
#[derive(Clone, Copy, Debug)]
pub struct UiBatch {
    /// Index of the first vertex in the frame's vertex buffer.
    pub start: u32,
    /// Number of vertices in the batch (a multiple of six).
    pub count: u32,
    /// Scissor rectangle in physical pixels, clamped to the target bounds when
    /// the batch is recorded.
    pub clip: UiRect,
    /// Fragment shader shape mode: `0` rounded rectangle, `1` glyph atlas
    /// coverage, `2` textured image, `3` rounded border, or `4` blurred shadow.
    pub mode: u32,
    /// Texture binding used for the batch.
    pub texture: UiTextureRef,
}

/// Counters describing the most recent UI render.
///
/// ```
/// use ignit_ui_render::UiRenderStats;
///
/// let stats = UiRenderStats::default();
/// assert_eq!(stats.vertices, 0);
/// assert_eq!(stats.batches, 0);
/// assert_eq!(stats.atlas_pages, 0);
/// ```
#[derive(Clone, Debug, Default)]
pub struct UiRenderStats {
    /// Total number of vertices generated for the frame.
    pub vertices: usize,
    /// Total number of batches generated for the frame.
    pub batches: usize,
    /// Number of glyph atlas pages reported by the last atlas upload.
    pub atlas_pages: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    _pad: [f32; 2],
}

const SHADER: &str = r#"
struct Screen {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var ui_texture: texture_2d<f32>;
@group(1) @binding(1) var ui_sampler: sampler;

struct VertexIn {
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) params: vec4<f32>,
    @location(4) aux: vec2<f32>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) params: vec4<f32>,
    @location(3) aux: vec2<f32>,
};

@vertex
fn vs_main(input: VertexIn) -> VertexOut {
    var output: VertexOut;
    let ndc = vec2<f32>(
        input.position.x / screen.size.x * 2.0 - 1.0,
        1.0 - input.position.y / screen.size.y * 2.0,
    );
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.color = input.color;
    output.uv = input.uv;
    output.params = input.params;
    output.aux = input.aux;
    return output;
}

fn rounded_distance(uv: vec2<f32>, params: vec4<f32>) -> f32 {
    let size = max(params.zw, vec2<f32>(1.0));
    let half = size * 0.5;
    let p = (uv - vec2<f32>(0.5)) * size;
    let radius = min(params.x, min(half.x, half.y));
    let q = abs(p) - (half - vec2<f32>(radius));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    var color = input.color;
    let sampled = textureSample(ui_texture, ui_sampler, input.uv);
    let mode = u32(input.params.y + 0.5);
    let distance = rounded_distance(input.uv, input.params);
    let aa = max(fwidth(distance), 0.0001);

    if (mode == 0u) {
        color.a *= 1.0 - smoothstep(-aa, aa, distance);
    } else if (mode == 1u) {
        color.a *= sampled.r;
    } else if (mode == 2u) {
        color *= sampled;
    } else if (mode == 3u) {
        let width = max(input.aux.x, 0.5);
        let outer = 1.0 - smoothstep(-aa, aa, distance);
        let inner = 1.0 - smoothstep(-aa, aa, distance + width);
        color.a *= max(outer - inner, 0.0);
    } else if (mode == 4u) {
        let blur = max(input.aux.x, 0.5);
        color.a *= 1.0 - smoothstep(-blur, blur, distance);
    }

    return color;
}
"#;

/// Batched wgpu renderer for a single UI draw list.
///
/// The renderer owns the UI shader pipeline, a growable vertex buffer, the
/// screen-size uniform, the white texture, registered image bind groups, and
/// the glyph atlas page textures. Pair it with [`UiLayerRenderer`] to plug it
/// into the application's overlay layers, or call [`UiRenderer::render`]
/// directly when recording into a custom target.
///
/// ```no_run
/// use ignit_ui_render::UiRenderer;
/// use wgpu::TextureFormat;
///
/// fn create_renderer(device: &wgpu::Device, queue: &wgpu::Queue) -> UiRenderer {
///     UiRenderer::new(device, queue, TextureFormat::Bgra8UnormSrgb)
/// }
/// ```
pub struct UiRenderer {
    pipeline: RenderPipeline,
    screen_buffer: Buffer,
    screen_bind_group: BindGroup,
    texture_layout: BindGroupLayout,
    sampler: Sampler,
    atlas_sampler: Sampler,
    page_textures: Vec<Texture>,
    page_bind_groups: Vec<BindGroup>,
    white_bind_group: BindGroup,
    image_bind_groups: HashMap<u64, BindGroup>,
    image_names: HashMap<String, u64>,
    next_image: u64,
    vertex_buffer: Buffer,
    vertex_capacity: u64,
    /// Statistics from the most recent render and atlas upload.
    pub stats: UiRenderStats,
    /// Per-root screen-space offsets applied on top of the root view scale.
    ///
    /// Keys are the root UI entities found by walking [`UiNode`] parents. Use
    /// [`UiRenderer::set_root_offset`] to populate this map.
    pub root_offsets: HashMap<Entity, UiPoint>,
}

impl UiRenderer {
    /// Creates a renderer with the default 1024-by-1024 glyph atlas page size.
    ///
    /// `format` must match the color target that [`UiRenderer::render`] draws
    /// into. The queue is used to initialize the internal white texture.
    pub fn new(device: &Device, queue: &Queue, format: TextureFormat) -> Self {
        Self::new_with_atlas_size(device, queue, format, 1024)
    }

    /// Creates a renderer with an explicit glyph atlas page size.
    ///
    /// Pass the page size reported by the glyph atlas source (typically
    /// [`TextEngine`]'s atlas) so uploaded pages fit the allocated textures.
    pub fn new_with_atlas_size(
        device: &Device,
        queue: &Queue,
        format: TextureFormat,
        atlas_page_size: u32,
    ) -> Self {
        let screen_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("ignit ui screen layout"),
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
        let texture_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("ignit ui texture layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let screen_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("ignit ui screen uniform"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("ignit ui screen bind group"),
            layout: &screen_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: screen_buffer.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("ignit ui sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("ignit ui atlas sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let atlas_texture = make_texture(
            device,
            "ignit ui atlas page",
            atlas_page_size,
            TextureFormat::R8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let white_texture = make_texture(
            device,
            "ignit ui white",
            1,
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &white_texture,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &[255u8; 4],
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let white_view = white_texture.create_view(&TextureViewDescriptor::default());
        let white_bind_group = make_texture_bind_group(
            device,
            &texture_layout,
            &white_view,
            &sampler,
            "ignit ui white bind group",
        );
        let atlas_view = atlas_texture.create_view(&TextureViewDescriptor::default());
        let atlas_bind_group = make_texture_bind_group(
            device,
            &texture_layout,
            &atlas_view,
            &atlas_sampler,
            "ignit ui atlas bind group",
        );

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("ignit ui shader"),
            source: ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("ignit ui pipeline layout"),
            bind_group_layouts: &[Some(&screen_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("ignit ui pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: std::mem::size_of::<UiVertex>() as u64,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &[
                        VertexAttribute {
                            format: VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        VertexAttribute {
                            format: VertexFormat::Float32x4,
                            offset: 8,
                            shader_location: 1,
                        },
                        VertexAttribute {
                            format: VertexFormat::Float32x2,
                            offset: 24,
                            shader_location: 2,
                        },
                        VertexAttribute {
                            format: VertexFormat::Float32x4,
                            offset: 32,
                            shader_location: 3,
                        },
                        VertexAttribute {
                            format: VertexFormat::Float32x2,
                            offset: 48,
                            shader_location: 4,
                        },
                    ],
                })],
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
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 256 * 1024;
        let vertex_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("ignit ui vertices"),
            size: vertex_capacity,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            screen_buffer,
            screen_bind_group,
            texture_layout,
            sampler,
            atlas_sampler,
            page_textures: vec![atlas_texture],
            page_bind_groups: vec![atlas_bind_group],
            white_bind_group,
            image_bind_groups: HashMap::new(),
            image_names: HashMap::new(),
            next_image: 1,
            vertex_buffer,
            vertex_capacity,
            stats: UiRenderStats::default(),
            root_offsets: HashMap::new(),
        }
    }

    /// Registers a named texture view for use by image draw commands.
    ///
    /// Returns a numeric id that is unique within this renderer. Draw commands
    /// refer to the texture by `name`; if the name is not registered (or has
    /// been unregistered) the image quad falls back to the white texture. The
    /// view is sampled linearly by the shader.
    ///
    /// ```no_run
    /// use ignit_ui_render::UiRenderer;
    ///
    /// fn register(
    ///     renderer: &mut UiRenderer,
    ///     device: &wgpu::Device,
    ///     view: wgpu::TextureView,
    /// ) -> u64 {
    ///     renderer.register_texture(device, "panel-texture", view)
    /// }
    /// ```
    pub fn register_texture(
        &mut self,
        device: &Device,
        name: impl Into<String>,
        view: TextureView,
    ) -> u64 {
        let id = self.next_image;
        self.next_image += 1;
        let bind_group = make_texture_bind_group(
            device,
            &self.texture_layout,
            &view,
            &self.sampler,
            "ignit ui image bind group",
        );
        self.image_bind_groups.insert(id, bind_group);
        self.image_names.insert(name.into(), id);
        id
    }

    /// Removes a previously registered image texture.
    ///
    /// The name mapping and bind group for `id` are dropped. Any later image
    /// draw command that used the removed name falls back to the white texture.
    pub fn unregister_texture(&mut self, id: u64) {
        self.image_bind_groups.remove(&id);
        self.image_names.retain(|_, candidate| *candidate != id);
    }

    /// Sets a screen-space offset for every draw command belonging to a UI
    /// root entity.
    ///
    /// The offset is applied after the root [`UiView`] scale, matching the
    /// transform used for the tree's geometry.
    pub fn set_root_offset(&mut self, root: Entity, offset: UiPoint) {
        self.root_offsets.insert(root, offset);
    }

    /// Uploads dirty glyph atlas pages to the renderer's page textures.
    ///
    /// Only pages reported by [`GlyphAtlas::take_dirty_pages`] are copied to
    /// the GPU. New pages allocate an R8 texture and bind group on demand, and
    /// [`UiRenderStats::atlas_pages`] is refreshed from the atlas. Call this
    /// before [`UiRenderer::render`] so text quads reference up-to-date pages.
    ///
    /// ```no_run
    /// use ignit_ui_render::UiRenderer;
    /// use ignit_ui_text::GlyphAtlas;
    ///
    /// fn upload(
    ///     renderer: &mut UiRenderer,
    ///     device: &wgpu::Device,
    ///     queue: &wgpu::Queue,
    ///     atlas: &mut GlyphAtlas,
    /// ) {
    ///     renderer.upload_atlas(device, queue, atlas);
    /// }
    /// ```
    pub fn upload_atlas(&mut self, device: &Device, queue: &Queue, atlas: &mut GlyphAtlas) {
        let pages = atlas.take_dirty_pages();
        for page_index in pages {
            while self.page_textures.len() <= page_index {
                let texture = make_texture(
                    device,
                    "ignit ui atlas page",
                    atlas.page_size(),
                    TextureFormat::R8Unorm,
                    TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                );
                let view = texture.create_view(&TextureViewDescriptor::default());
                let bind_group = make_texture_bind_group(
                    device,
                    &self.texture_layout,
                    &view,
                    &self.atlas_sampler,
                    "ignit ui atlas page bind group",
                );
                self.page_textures.push(texture);
                self.page_bind_groups.push(bind_group);
            }
            let page = &atlas.pages[page_index];
            queue.write_texture(
                TexelCopyTextureInfo {
                    texture: &self.page_textures[page_index],
                    mip_level: 0,
                    origin: Origin3d::ZERO,
                    aspect: TextureAspect::All,
                },
                &page.pixels,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(page.size),
                    rows_per_image: Some(page.size),
                },
                Extent3d {
                    width: page.size,
                    height: page.size,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.stats.atlas_pages = atlas.page_count();
    }

    /// Records the batched UI pass into `encoder` for `target`.
    ///
    /// The method gathers vertices and batches from `draw`, shaping text with
    /// `text` and reading UI root transforms and debug settings from `world`.
    /// It writes the screen-size uniform and vertex data, then records a single
    /// render pass that loads the existing target contents, binds textures, and
    /// applies a scissor rectangle per batch. `screen` is the target size in
    /// physical pixels and must match the positions' coordinate space.
    ///
    /// Nothing is recorded when no vertices are produced. The renderer submits
    /// no commands itself; the caller owns the encoder and its submission.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        target: &TextureView,
        draw: &UiDrawList,
        text: &mut TextEngine,
        world: &World,
        screen: (f32, f32),
    ) {
        let mut vertices = Vec::new();
        let mut batches: Vec<UiBatch> = Vec::new();
        let debug = world
            .get_resource::<UiDebugSettings>()
            .map(|settings| *settings)
            .unwrap_or_default();
        let mut text_outlines = Vec::new();
        let scene_uv = world
            .get_resource::<SceneTargetSurface>()
            .and_then(|target| {
                let width = target.width as f32;
                let height = target.height as f32;
                let [x, y, w, h] = target.source;
                (width > 0.0 && height > 0.0 && w > 0.0 && h > 0.0).then_some([
                    x / width,
                    y / height,
                    (x + w) / width,
                    (y + h) / height,
                ])
            });
        for command in &draw.commands {
            self.push_command(
                &mut vertices,
                &mut batches,
                command,
                text,
                world,
                debug.enabled && debug.text_quads,
                &mut text_outlines,
                scene_uv,
            );
        }
        self.push_debug_overlays(&mut vertices, &mut batches, world, debug, &text_outlines);
        self.stats.vertices = vertices.len();
        self.stats.batches = batches.len();
        if vertices.is_empty() {
            return;
        }
        let uniform = ScreenUniform {
            size: [screen.0.max(1.0), screen.1.max(1.0)],
            _pad: [0.0; 2],
        };
        queue.write_buffer(&self.screen_buffer, 0, bytemuck::bytes_of(&uniform));

        let bytes = bytemuck::cast_slice(&vertices);
        if bytes.len() as u64 > self.vertex_capacity {
            self.vertex_capacity = (bytes.len() as u64).next_power_of_two();
            self.vertex_buffer = device.create_buffer(&BufferDescriptor {
                label: Some("ignit ui vertices"),
                size: self.vertex_capacity,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.vertex_buffer, 0, bytes);

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("ignit ui pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));

        let bounds = UiRect::new(0.0, 0.0, screen.0, screen.1);
        for batch in &batches {
            if batch.count == 0 {
                continue;
            }
            let Some(clip) = batch.clip.intersect(bounds) else {
                continue;
            };
            let bind_group = match batch.texture {
                UiTextureRef::White => &self.white_bind_group,
                UiTextureRef::Atlas(page) => self
                    .page_bind_groups
                    .get(page)
                    .unwrap_or(&self.white_bind_group),
                UiTextureRef::Image(id) => self
                    .image_bind_groups
                    .get(&id)
                    .unwrap_or(&self.white_bind_group),
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.set_scissor_rect(
                clip.x.floor().max(0.0) as u32,
                clip.y.floor().max(0.0) as u32,
                clip.width.ceil().max(1.0) as u32,
                clip.height.ceil().max(1.0) as u32,
            );
            pass.draw(batch.start..batch.start + batch.count, 0..1);
        }
    }

    fn push_debug_overlays(
        &self,
        vertices: &mut Vec<UiVertex>,
        batches: &mut Vec<UiBatch>,
        world: &World,
        debug: UiDebugSettings,
        text_outlines: &[UiRect],
    ) {
        if !debug.enabled {
            return;
        }

        let mut outlines: Vec<(UiRect, [f32; 4], f32)> = Vec::new();
        if debug.batches {
            for batch in batches.iter() {
                let start = batch.start as usize;
                let end = start.saturating_add(batch.count as usize);
                let Some(slice) = vertices.get(start..end) else {
                    continue;
                };
                if let Some(rect) = vertex_bounds(slice) {
                    outlines.push((rect, debug_batch_color(batch.texture), 1.0));
                }
            }
        }
        if debug.clips {
            for batch in batches.iter() {
                outlines.push((batch.clip, [0.95, 0.35, 0.95, 0.9], 1.0));
            }
        }
        if debug.text_quads {
            for rect in text_outlines {
                outlines.push((*rect, [1.0, 1.0, 1.0, 0.55], 1.0));
            }
        }
        if debug.focus {
            let focused = world
                .get_resource::<UiFocusState>()
                .and_then(|state| state.focused);
            let computed = world.get_component_store::<UiComputed>();
            if let Some(computed) = computed {
                for entity in world.entities() {
                    let Some(rect) = computed.get_component(entity.index) else {
                        continue;
                    };
                    if !rect.visible {
                        continue;
                    }
                    if focused == Some(entity) {
                        outlines.push((rect.rect, [0.45, 1.0, 0.55, 0.95], 2.0));
                    }
                }
            }
            if let Some(interactions) = world.get_component_store::<UiInteraction>() {
                for entity in world.entities() {
                    let Some(interaction) = interactions.get_component(entity.index) else {
                        continue;
                    };
                    if interaction.disabled || !interaction.hovered {
                        continue;
                    }
                    let Some(rect) = world
                        .get_component_store::<UiComputed>()
                        .and_then(|store| store.get_component(entity.index).copied())
                    else {
                        continue;
                    };
                    if rect.visible {
                        outlines.push((rect.rect, [1.0, 0.85, 0.25, 0.95], 1.5));
                    }
                }
            }
        }

        for (rect, color, width) in outlines {
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            push_quad(
                vertices,
                batches,
                rect,
                color,
                [0.0; 4],
                [0.0, 3.0, rect.width, rect.height],
                [width, 0.0],
                None,
                UiTextureRef::White,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_command(
        &self,
        vertices: &mut Vec<UiVertex>,
        batches: &mut Vec<UiBatch>,
        command: &UiDrawCommand,
        text: &mut TextEngine,
        world: &World,
        collect_text_outlines: bool,
        text_outlines: &mut Vec<UiRect>,
        scene_uv: Option<[f32; 4]>,
    ) {
        match command {
            UiDrawCommand::Shadow {
                entity,
                rect,
                color,
                offset,
                blur,
                spread,
                radius,
                clip,
            } => {
                let (scale, origin) = self.transform(world, *entity);
                let rect = transform_rect(
                    UiRect::new(
                        rect.x + offset.x - spread,
                        rect.y + offset.y - spread,
                        rect.width + spread * 2.0,
                        rect.height + spread * 2.0,
                    ),
                    scale,
                    origin,
                );
                push_quad(
                    vertices,
                    batches,
                    rect,
                    *color,
                    [0.0, 0.0, 1.0, 1.0],
                    [radius[0] * scale, 4.0, rect.width, rect.height],
                    [blur * scale, 0.0],
                    clip.map(|clip| transform_rect(clip, scale, origin)),
                    UiTextureRef::White,
                );
            }
            UiDrawCommand::Rect {
                entity,
                rect,
                color,
                radius,
                clip,
            } => {
                let (scale, origin) = self.transform(world, *entity);
                let rect = transform_rect(*rect, scale, origin);
                push_quad(
                    vertices,
                    batches,
                    rect,
                    *color,
                    [0.0, 0.0, 1.0, 1.0],
                    [radius[0] * scale, 0.0, rect.width, rect.height],
                    [0.0; 2],
                    clip.map(|clip| transform_rect(clip, scale, origin)),
                    UiTextureRef::White,
                );
            }
            UiDrawCommand::Border {
                entity,
                rect,
                width,
                color,
                radius,
                clip,
            } => {
                let (scale, origin) = self.transform(world, *entity);
                let rect = transform_rect(*rect, scale, origin);
                push_quad(
                    vertices,
                    batches,
                    rect,
                    *color,
                    [0.0, 0.0, 1.0, 1.0],
                    [radius[0] * scale, 3.0, rect.width, rect.height],
                    [width * scale, 0.0],
                    clip.map(|clip| transform_rect(clip, scale, origin)),
                    UiTextureRef::White,
                );
            }
            UiDrawCommand::Line {
                entity,
                rect,
                color,
                clip,
            } => {
                let (scale, origin) = self.transform(world, *entity);
                let rect = transform_rect(*rect, scale, origin);
                push_quad(
                    vertices,
                    batches,
                    rect,
                    *color,
                    [0.0, 0.0, 1.0, 1.0],
                    [0.0, 0.0, rect.width, rect.height],
                    [0.0; 2],
                    clip.map(|clip| transform_rect(clip, scale, origin)),
                    UiTextureRef::White,
                );
            }
            UiDrawCommand::Image {
                entity,
                rect,
                texture,
                tint,
                uv,
                clip,
                ..
            } => {
                let (scale, origin) = self.transform(world, *entity);
                let rect = transform_rect(*rect, scale, origin);
                let texture_ref = self
                    .image_names
                    .get(texture)
                    .filter(|id| self.image_bind_groups.contains_key(id))
                    .map(|id| UiTextureRef::Image(*id))
                    .unwrap_or(UiTextureRef::White);
                let uv = if texture == SCENE_VIEWPORT_TEXTURE {
                    scene_uv.unwrap_or(*uv)
                } else {
                    *uv
                };
                push_quad(
                    vertices,
                    batches,
                    rect,
                    *tint,
                    uv,
                    [0.0, 2.0, rect.width, rect.height],
                    [0.0; 2],
                    clip.map(|clip| transform_rect(clip, scale, origin)),
                    texture_ref,
                );
            }
            UiDrawCommand::Text {
                entity,
                rect,
                text: value,
                style,
                clip,
                caret,
                selection,
            } => {
                let mut rect = UiRect {
                    x: rect.x.round(),
                    y: rect.y.round(),
                    ..*rect
                };
                let (scale, origin) = self.transform(world, *entity);
                let text_style = text_style(style);
                let shaped = text.shape(value, &text_style, rect.width);
                let (offset_x, offset_y) =
                    text_alignment_offset(rect, shaped.width, shaped.height, style);
                rect.x += offset_x.round();
                rect.y += offset_y.round();
                if !text_intersects_clip(rect, shaped.width, shaped.height, *clip) {
                    return;
                }
                if collect_text_outlines {
                    text_outlines.push(transform_rect(
                        UiRect::new(rect.x, rect.y, shaped.width, shaped.height),
                        scale,
                        origin,
                    ));
                }
                let quads = text.quads(&shaped);
                let clip = clip.map(|clip| transform_rect(clip, scale, origin));
                if let Some((start, end)) = selection {
                    for highlight in text.selection_rects(&shaped, *start, *end) {
                        push_quad(
                            vertices,
                            batches,
                            transform_rect(
                                UiRect::new(
                                    rect.x + highlight[0],
                                    rect.y + highlight[1],
                                    highlight[2],
                                    highlight[3],
                                ),
                                scale,
                                origin,
                            ),
                            [0.32, 0.56, 0.95, 0.35],
                            [0.0; 4],
                            [0.0; 4],
                            [0.0; 2],
                            clip,
                            UiTextureRef::White,
                        );
                    }
                }
                for quad in quads {
                    let rect = snap_glyph_rect(transform_rect(
                        UiRect::new(
                            rect.x + quad.rect[0],
                            rect.y + quad.rect[1],
                            quad.rect[2],
                            quad.rect[3],
                        ),
                        scale,
                        origin,
                    ));
                    push_quad(
                        vertices,
                        batches,
                        rect,
                        quad.color,
                        quad.uv,
                        [0.0, 1.0, rect.width, rect.height],
                        [0.0; 2],
                        clip,
                        UiTextureRef::Atlas(quad.page),
                    );
                }
                if let Some(cursor) = caret
                    && let Some(caret_rect) = text.cursor_rect(&shaped, *cursor)
                {
                    let caret_rect = transform_rect(
                        UiRect::new(
                            rect.x + caret_rect[0],
                            rect.y + caret_rect[1],
                            caret_rect[2],
                            caret_rect[3],
                        ),
                        scale,
                        origin,
                    );
                    push_quad(
                        vertices,
                        batches,
                        caret_rect,
                        [0.92, 0.94, 1.0, 0.9],
                        [0.0, 0.0, 1.0, 1.0],
                        [0.0, 0.0, caret_rect.width, caret_rect.height],
                        [0.0; 2],
                        clip,
                        UiTextureRef::White,
                    );
                }
            }
        }
    }

    fn transform(&self, world: &World, entity: Entity) -> (f32, UiPoint) {
        let mut root = entity;
        let nodes = world.get_component_store::<UiNode>();
        let views = world.get_component_store::<UiView>();
        while let Some(node) = nodes
            .as_ref()
            .and_then(|store| store.get_component(root.index))
        {
            let Some(parent) = node.parent else {
                break;
            };
            root = parent;
        }
        let view = views
            .as_ref()
            .and_then(|store| store.get_component(root.index));
        let scale = view.map(|view| view.scale).unwrap_or(1.0);
        let extra = self.root_offsets.get(&root).copied().unwrap_or_default();
        (scale, extra)
    }
}

/// A [`LayerRenderer`] that draws the retained UI as an overlay at
/// `RenderLayer::UI`.
///
/// The layer shares an [`Arc`]-wrapped [`TextEngine`] between the UI update
/// system and the renderer. On each frame it begins text shaping, uploads any
/// dirty glyph atlas pages, and records the UI pass into a command buffer that
/// is returned through `OverlaySubmission::MainSubmit`. It also tracks the
/// reserved scene-viewport and render-stage debug atlas ECS resources, keeping
/// their textures registered with the inner [`UiRenderer`] whenever the
/// published view or revision changes.
///
/// ```no_run
/// use std::sync::{Arc, Mutex};
/// use ignit_ui_render::UiLayerRenderer;
/// use ignit_ui_text::TextEngine;
/// use wgpu::TextureFormat;
///
/// fn create_layer(
///     device: &wgpu::Device,
///     queue: &wgpu::Queue,
///     text: Arc<Mutex<TextEngine>>,
/// ) -> UiLayerRenderer {
///     UiLayerRenderer::new(device, queue, TextureFormat::Bgra8UnormSrgb, text)
/// }
/// ```
pub struct UiLayerRenderer {
    /// The inner batched quad renderer.
    pub renderer: UiRenderer,
    /// Shared text engine used for shaping, glyph layout, and the glyph atlas.
    pub text: Arc<Mutex<TextEngine>>,
    scene_texture: Option<u64>,
    scene_revision: u64,
    debug_atlas_texture: Option<u64>,
    debug_atlas_revision: u64,
    asset_textures: HashMap<String, Option<CachedAssetTexture>>,
}

struct CachedAssetTexture {
    id: u64,
    _texture: LoadedTexture,
    embedded: Option<UiEmbeddedTexture>,
}

impl UiLayerRenderer {
    /// Creates a UI layer renderer targeting `format` with a shared text engine.
    ///
    /// The glyph atlas page size is read from `text` and passed to the inner
    /// [`UiRenderer`] so atlas uploads match the renderer's page textures.
    pub fn new(
        device: &Device,
        queue: &Queue,
        format: TextureFormat,
        text: Arc<Mutex<TextEngine>>,
    ) -> Self {
        let atlas_page_size = text
            .lock()
            .expect("ui text mutex poisoned")
            .atlas
            .page_size();
        Self {
            renderer: UiRenderer::new_with_atlas_size(device, queue, format, atlas_page_size),
            text,
            scene_texture: None,
            scene_revision: u64::MAX,
            debug_atlas_texture: None,
            debug_atlas_revision: u64::MAX,
            asset_textures: HashMap::new(),
        }
    }
}

impl LayerRenderer for UiLayerRenderer {
    fn layer(&self) -> RenderLayer {
        RenderLayer::UI
    }

    fn submission(&self) -> OverlaySubmission {
        OverlaySubmission::MainSubmit
    }

    fn debug_name(&self) -> &str {
        "ignit-ui"
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(encoder) = ctx.encoder else {
            return;
        };
        let Some(draw) = ctx.ecs.get_resource::<UiDrawList>() else {
            return;
        };
        self.render_draw(
            ctx.device,
            ctx.queue,
            encoder,
            ctx.target_view,
            &draw,
            ctx.ecs,
            ctx.screen_size,
        );
    }

    fn render_main_submit(&mut self, ctx: RenderOverlayContext) -> Vec<wgpu::CommandBuffer> {
        self.sync_scene_texture(ctx.device, ctx.ecs);
        self.sync_debug_atlas(ctx.device, ctx.ecs);
        self.sync_asset_textures(ctx.device, ctx.queue, ctx.ecs);
        let Some(draw) = ctx.ecs.get_resource::<UiDrawList>() else {
            return Vec::new();
        };
        if draw.commands.is_empty() {
            return Vec::new();
        }
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ignit ui overlay"),
            });
        self.render_draw(
            ctx.device,
            ctx.queue,
            &mut encoder,
            ctx.target_view,
            &draw,
            ctx.ecs,
            ctx.screen_size,
        );
        vec![encoder.finish()]
    }
}

impl UiLayerRenderer {
    /// Keeps the reserved scene-viewport texture registered with the UI
    /// renderer when the runtime publishes (or drops) its offscreen target.
    fn sync_scene_texture(&mut self, device: &Device, world: &World) {
        let target = world.get_resource::<SceneTargetSurface>();
        let revision = target.as_ref().map_or(u64::MAX, |target| target.revision);
        if revision == self.scene_revision {
            return;
        }
        if let Some(id) = self.scene_texture.take() {
            self.renderer.unregister_texture(id);
        }
        self.scene_texture = target
            .as_ref()
            .and_then(|target| target.view.clone())
            .map(|view| {
                self.renderer
                    .register_texture(device, SCENE_VIEWPORT_TEXTURE, view)
            });
        self.scene_revision = revision;
    }

    /// Keeps the render-stage atlas registered with the UI renderer.
    ///
    /// The runtime republishes the resource every frame; the revision check
    /// keeps the bind group stable until the renderer recreates the atlas.
    fn sync_debug_atlas(&mut self, device: &Device, world: &World) {
        let atlas = world.get_resource::<DebugViewAtlas>();
        let revision = atlas.as_ref().map_or(u64::MAX, |atlas| atlas.revision);
        if revision == self.debug_atlas_revision {
            return;
        }
        if let Some(id) = self.debug_atlas_texture.take() {
            self.renderer.unregister_texture(id);
        }
        self.debug_atlas_texture =
            atlas
                .as_ref()
                .and_then(|atlas| atlas.view.clone())
                .map(|view| {
                    self.renderer
                        .register_texture(device, DEBUG_VIEW_ATLAS_TEXTURE, view)
                });
        self.debug_atlas_revision = revision;
    }

    /// Loads and registers image textures requested through `UiImage` or
    /// `UiDropdownExtras` keys prefixed with `asset:` or `embed:`.
    ///
    /// `asset:` keys read an image or `.dds` file through the file manager;
    /// `embed:` keys upload RGBA8 pixels from the [`UiEmbeddedTextures`]
    /// resource. Entries are cached by key and dropped once no UI node
    /// requests them anymore. Failed loads are cached as `None` so a missing
    /// texture does not retry every frame while a node still references it.
    fn sync_asset_textures(&mut self, device: &Device, queue: &Queue, world: &World) {
        enum Request {
            Asset(String),
            Embedded,
        }
        let mut requested: HashMap<String, Request> = HashMap::new();
        let request_key = |key: &str, requested: &mut HashMap<String, Request>| {
            if let Some(path) = key.strip_prefix("asset:") {
                if !path.is_empty() {
                    requested.insert(key.to_string(), Request::Asset(path.to_string()));
                }
            } else if key.starts_with("embed:") {
                requested.insert(key.to_string(), Request::Embedded);
            }
        };
        if let Some(images) = world.get_component_store::<UiImage>() {
            for entity in world.entities() {
                if let Some(image) = images.get_component(entity.index) {
                    request_key(&image.texture, &mut requested);
                }
            }
        }
        if let Some(extras) = world.get_component_store::<UiDropdownExtras>() {
            let widgets = world.get_component_store::<UiWidget>();
            for entity in world.entities() {
                let Some(extras) = extras.get_component(entity.index) else {
                    continue;
                };
                let mut request_option = |index: usize| {
                    if let Some(image) = extras.images.get(index).and_then(|image| image.as_deref())
                    {
                        request_key(image, &mut requested);
                    }
                };
                match widgets
                    .as_ref()
                    .and_then(|store| store.get_component(entity.index))
                {
                    Some(UiWidget {
                        spec: UiWidgetSpec::Dropdown { open, selected, .. },
                        dropdown_scroll,
                        dropdown_visible,
                        ..
                    }) if *open => {
                        request_option(*selected);
                        let start = (*dropdown_scroll).min(extras.images.len());
                        let end = (start + *dropdown_visible).min(extras.images.len());
                        for index in start..end {
                            request_option(index);
                        }
                    }
                    Some(UiWidget {
                        spec: UiWidgetSpec::Dropdown { selected, .. },
                        ..
                    }) => request_option(*selected),
                    _ => {
                        for index in 0..extras.images.len() {
                            request_option(index);
                        }
                    }
                }
            }
        }
        let embedded = world.get_resource::<UiEmbeddedTextures>();
        let stale: Vec<String> = self
            .asset_textures
            .keys()
            .filter(|key| !requested.contains_key(*key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(Some(cached)) = self.asset_textures.remove(&key) {
                self.renderer.unregister_texture(cached.id);
            }
        }
        for (key, request) in requested {
            let current_embedded = embedded.as_ref().and_then(|textures| textures.0.get(&key));
            if let Some(existing) = self.asset_textures.get(&key) {
                let keep = match (&request, existing) {
                    (Request::Asset(_), _) | (Request::Embedded, None) => true,
                    (Request::Embedded, Some(cached)) => {
                        cached.embedded.as_ref() == current_embedded
                    }
                };
                if keep {
                    continue;
                }
                if let Some(Some(cached)) = self.asset_textures.remove(&key) {
                    self.renderer.unregister_texture(cached.id);
                }
            }
            let cached_embedded = match &request {
                Request::Embedded => current_embedded.cloned(),
                Request::Asset(_) => None,
            };
            let (descriptor, label) = match &request {
                Request::Asset(path) => (
                    LoadedTextureDescriptor::File {
                        path: path.as_str().into(),
                        usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                    },
                    path.clone(),
                ),
                Request::Embedded => {
                    let Some(source) = &cached_embedded else {
                        // The pixels may be published on a later frame; retry
                        // without poisoning the cache.
                        continue;
                    };
                    let expected = source.width as usize * source.height as usize * 4;
                    if source.width == 0 || source.height == 0 || source.pixels.len() != expected {
                        log::warn!(
                            "UI embedded texture '{key}' has invalid RGBA data ({}x{}, {} bytes)",
                            source.width,
                            source.height,
                            source.pixels.len()
                        );
                        self.asset_textures.insert(key, None);
                        continue;
                    }
                    (
                        LoadedTextureDescriptor::Data {
                            pixels: source.pixels.clone(),
                            size: LoadedTextureSize {
                                width: source.width,
                                height: source.height,
                                depth_or_array_layers: 1,
                                base_mip: 0,
                                mip_levels: 1,
                            },
                            usages: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                            format: TextureFormat::Rgba8UnormSrgb,
                            texture_dimension: TextureDimension::D2,
                            texture_view_dimension: TextureViewDimension::D2,
                            filter_mode: LoadedFilterMode::linear(),
                        },
                        key.clone(),
                    )
                }
            };
            match LoadedTexture::from_descriptor_or_fallback(&descriptor, device, queue) {
                Ok(texture) => {
                    let view = texture.view().clone();
                    let id = self.renderer.register_texture(device, key.clone(), view);
                    self.asset_textures.insert(
                        key,
                        Some(CachedAssetTexture {
                            id,
                            _texture: texture,
                            embedded: cached_embedded,
                        }),
                    );
                }
                Err(error) => {
                    log::warn!("UI image texture '{label}' failed to load: {error}");
                    self.asset_textures.insert(key, None);
                }
            }
        }
    }

    /// Records the UI pass into `encoder`.
    ///
    /// Main-submit overlays record after every main-encoder layer, including
    /// the debug renderer, so the debug UI stays above wireframes and bounds.
    #[allow(clippy::too_many_arguments)]
    fn render_draw(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        target: &wgpu::TextureView,
        draw: &UiDrawList,
        world: &World,
        screen: (f32, f32),
    ) {
        let mut text = self.text.lock().expect("ui text mutex poisoned");
        text.begin_frame();
        self.renderer.upload_atlas(device, queue, &mut text.atlas);
        self.renderer.render(
            device, queue, encoder, target, draw, &mut text, world, screen,
        );
    }
}

fn text_style(style: &UiResolvedTextStyle) -> UiTextStyle {
    UiTextStyle {
        size: style.size,
        line_height: style.line_height,
        color: ignit_ui::UiColor::Rgba(style.color),
        family: style.family.clone(),
        weight: style.weight,
        wrap: style.wrap,
        ellipsis: style.ellipsis,
        center_glyphs: style.center_glyphs,
        align: style.align,
        vertical_align: style.vertical_align,
    }
}

fn text_alignment_offset(
    rect: UiRect,
    text_width: f32,
    text_height: f32,
    style: &UiResolvedTextStyle,
) -> (f32, f32) {
    let x = match style.align {
        ignit_ui::UiTextAlign::Center => ((rect.width - text_width) * 0.5).max(0.0),
        ignit_ui::UiTextAlign::End => (rect.width - text_width).max(0.0),
        _ => 0.0,
    };
    let y = match style.vertical_align {
        ignit_ui::UiTextAlign::Center => ((rect.height - text_height) * 0.5).max(0.0),
        ignit_ui::UiTextAlign::End => (rect.height - text_height).max(0.0),
        _ => 0.0,
    };
    (x, y)
}

fn text_intersects_clip(
    rect: UiRect,
    text_width: f32,
    text_height: f32,
    clip: Option<UiRect>,
) -> bool {
    clip.is_none_or(|clip| {
        clip.intersect(UiRect::new(
            rect.x,
            rect.y,
            text_width.max(1.0),
            text_height.max(1.0),
        ))
        .is_some()
    })
}

fn transform_rect(rect: UiRect, scale: f32, origin: UiPoint) -> UiRect {
    UiRect {
        x: origin.x + rect.x * scale,
        y: origin.y + rect.y * scale,
        width: rect.width * scale,
        height: rect.height * scale,
    }
}

/// Aligns a physical-space glyph quad to the pixel grid.
///
/// Fractional display scales (such as 1.5x) and arbitrary zoom turn logical
/// coordinates into half-pixel physical origins and edges. Aligning all four
/// quad edges to whole physical pixels keeps the rasterized glyph bitmap
/// centered on destination texels without shifting or dropping columns/rows.
fn snap_glyph_rect(rect: UiRect) -> UiRect {
    let x = rect.x.round();
    let y = rect.y.round();
    let right = (rect.x + rect.width).round().max(x + 1.0);
    let bottom = (rect.y + rect.height).round().max(y + 1.0);
    UiRect::new(x, y, right - x, bottom - y)
}

#[allow(clippy::too_many_arguments)]
fn vertex_bounds(vertices: &[UiVertex]) -> Option<UiRect> {
    let first = vertices.first()?;
    let mut min = first.position;
    let mut max = first.position;
    for vertex in &vertices[1..] {
        min[0] = min[0].min(vertex.position[0]);
        min[1] = min[1].min(vertex.position[1]);
        max[0] = max[0].max(vertex.position[0]);
        max[1] = max[1].max(vertex.position[1]);
    }
    (max[0] > min[0] && max[1] > min[1])
        .then(|| UiRect::new(min[0], min[1], max[0] - min[0], max[1] - min[1]))
}

fn debug_batch_color(texture: UiTextureRef) -> [f32; 4] {
    match texture {
        UiTextureRef::White => [0.30, 0.82, 1.00, 0.55],
        UiTextureRef::Atlas(_) => [0.45, 1.00, 0.55, 0.55],
        UiTextureRef::Image(_) => [1.00, 0.72, 0.25, 0.55],
    }
}

#[allow(clippy::too_many_arguments)]
fn push_quad(
    vertices: &mut Vec<UiVertex>,
    batches: &mut Vec<UiBatch>,
    rect: UiRect,
    color: [f32; 4],
    uv: [f32; 4],
    params: [f32; 4],
    aux: [f32; 2],
    clip: Option<UiRect>,
    texture: UiTextureRef,
) {
    let clip = clip.unwrap_or(rect);
    let start = vertices.len() as u32;
    let x = rect.x;
    let y = rect.y;
    let w = rect.width.max(0.0);
    let h = rect.height.max(0.0);
    let quad = [
        ([x, y], [uv[0], uv[1]]),
        ([x + w, y], [uv[2], uv[1]]),
        ([x + w, y + h], [uv[2], uv[3]]),
        ([x, y], [uv[0], uv[1]]),
        ([x + w, y + h], [uv[2], uv[3]]),
        ([x, y + h], [uv[0], uv[3]]),
    ];
    for (position, uv) in quad {
        vertices.push(UiVertex {
            position,
            color,
            uv,
            params,
            aux,
        });
    }
    let mode = params[1] as u32;
    if let Some(last) = batches.last_mut()
        && last.mode == mode
        && last.texture == texture
        && last.clip == clip
    {
        last.count += 6;
        return;
    }
    batches.push(UiBatch {
        start,
        count: 6,
        clip,
        mode,
        texture,
    });
}

fn make_texture(
    device: &Device,
    label: &str,
    size: u32,
    format: TextureFormat,
    usage: wgpu::TextureUsages,
) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn make_texture_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    view: &TextureView,
    sampler: &Sampler,
    label: &str,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> UiRect {
        UiRect::new(x, y, w, h)
    }

    #[test]
    fn text_alignment_offsets_follow_style() {
        let rect = rect(10.0, 20.0, 100.0, 40.0);
        let mut style = UiResolvedTextStyle::from(&UiTextStyle {
            align: ignit_ui::UiTextAlign::Center,
            vertical_align: ignit_ui::UiTextAlign::Center,
            ..Default::default()
        });
        style.color = [1.0; 4];
        assert_eq!(
            text_alignment_offset(rect, 40.0, 20.0, &style),
            (30.0, 10.0)
        );
        style.align = ignit_ui::UiTextAlign::End;
        style.vertical_align = ignit_ui::UiTextAlign::End;
        assert_eq!(
            text_alignment_offset(rect, 40.0, 20.0, &style),
            (60.0, 20.0)
        );
        style.align = ignit_ui::UiTextAlign::Start;
        style.vertical_align = ignit_ui::UiTextAlign::Start;
        assert_eq!(text_alignment_offset(rect, 40.0, 20.0, &style), (0.0, 0.0));
    }

    #[test]
    fn scrolled_text_uses_shaped_height_for_clip_culling() {
        let viewport = rect(0.0, 100.0, 300.0, 200.0);
        // Content rect origin shifted far above the viewport by scroll_y, but
        // the shaped text block still extends into the visible clip region.
        let origin = rect(0.0, -1000.0, 300.0, 200.0);
        assert!(text_intersects_clip(origin, 300.0, 1500.0, Some(viewport)));
        assert!(!text_intersects_clip(origin, 300.0, 500.0, Some(viewport)));
        assert!(text_intersects_clip(
            rect(0.0, 120.0, 300.0, 200.0),
            100.0,
            50.0,
            Some(viewport)
        ));
        assert!(!text_intersects_clip(
            rect(0.0, 0.0, 300.0, 50.0),
            100.0,
            50.0,
            Some(viewport)
        ));
    }

    #[test]
    fn ui_shader_validates() {
        let module = wgpu::naga::front::wgsl::parse_str(SHADER).expect("WGSL parses");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator.validate(&module).expect("WGSL validates");
    }

    #[test]
    fn quads_merge_into_one_batch_when_state_matches() {
        let mut vertices = Vec::new();
        let mut batches = Vec::new();
        push_quad(
            &mut vertices,
            &mut batches,
            rect(0.0, 0.0, 10.0, 10.0),
            [1.0; 4],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 10.0, 10.0],
            [0.0; 2],
            Some(rect(0.0, 0.0, 100.0, 100.0)),
            UiTextureRef::White,
        );
        push_quad(
            &mut vertices,
            &mut batches,
            rect(20.0, 0.0, 10.0, 10.0),
            [1.0; 4],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 10.0, 10.0],
            [0.0; 2],
            Some(rect(0.0, 0.0, 100.0, 100.0)),
            UiTextureRef::White,
        );
        assert_eq!(vertices.len(), 12);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].count, 12);
    }

    #[test]
    fn clipping_splits_batches() {
        let mut vertices = Vec::new();
        let mut batches = Vec::new();
        for clip in [rect(0.0, 0.0, 10.0, 10.0), rect(0.0, 0.0, 20.0, 20.0)] {
            push_quad(
                &mut vertices,
                &mut batches,
                rect(0.0, 0.0, 10.0, 10.0),
                [1.0; 4],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 10.0, 10.0],
                [0.0; 2],
                Some(clip),
                UiTextureRef::White,
            );
        }
        assert_eq!(batches.len(), 2);
    }

    #[test]
    fn root_transform_scales_and_offsets() {
        let transformed = transform_rect(rect(10.0, 20.0, 30.0, 40.0), 2.0, UiPoint::new(5.0, 7.0));
        assert_eq!(transformed, rect(25.0, 47.0, 60.0, 80.0));
    }

    #[test]
    fn glyph_quads_snap_to_physical_pixels_at_fractional_scale() {
        let transformed = transform_rect(rect(11.0, 13.0, 8.0, 12.0), 1.5, UiPoint::new(0.0, 0.0));
        assert_eq!(transformed.x, 16.5);
        assert_eq!(transformed.y, 19.5);
        let snapped = snap_glyph_rect(transformed);
        assert_eq!(snapped.x, 17.0);
        assert_eq!(snapped.y, 20.0);
        assert_eq!(snapped.width, transformed.width);
        assert_eq!(snapped.height, transformed.height);
    }

    #[test]
    fn glyph_rects_snap_all_edges_to_physical_pixels() {
        let snapped = snap_glyph_rect(rect(10.625, 20.375, 13.5, 14.25));
        assert_eq!(snapped, rect(11.0, 20.0, 13.0, 15.0));
        let boundary = snap_glyph_rect(rect(89.0, 90.5, 18.0, 19.0));
        assert_eq!(boundary, rect(89.0, 91.0, 18.0, 19.0));
        assert_eq!(
            snap_glyph_rect(rect(0.2, 0.2, 0.1, 0.1)),
            rect(0.0, 0.0, 1.0, 1.0)
        );
    }
}
