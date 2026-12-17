//! Render-stage inspection views.
//!
//! Two presentation modes share one pipeline set:
//!
//! * [`DebugView`] selected for the fullscreen pass overwrites the final image
//!   with a single stage buffer.
//! * [`DebugViewRenderer::record_tiles`] draws every stage into a fixed tile
//!   atlas that the debug UI samples for its pipeline overview.
//!
//! The renderer records both last when they are enabled.

use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, Buffer, BufferBindingType,
    BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites, CommandEncoder,
    ComputePassDescriptor, ComputePipeline, ComputePipelineDescriptor, Device, Extent3d,
    FragmentState, LoadOp, Operations, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology,
    Queue, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline,
    RenderPipelineDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, Texture,
    TextureDescriptor, TextureDimension, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};

/// Tiles per atlas row.
pub const DEBUG_VIEW_COLUMNS: u32 = 4;
/// Atlas rows.
pub const DEBUG_VIEW_ROWS: u32 = 6;
/// Per-tile width in pixels.
pub const DEBUG_VIEW_TILE_WIDTH: u32 = 256;
/// Per-tile height in pixels.
pub const DEBUG_VIEW_TILE_HEIGHT: u32 = 144;
/// Width of the stage atlas.
pub const DEBUG_VIEW_ATLAS_WIDTH: u32 = DEBUG_VIEW_COLUMNS * DEBUG_VIEW_TILE_WIDTH;
/// Height of the stage atlas.
pub const DEBUG_VIEW_ATLAS_HEIGHT: u32 = DEBUG_VIEW_ROWS * DEBUG_VIEW_TILE_HEIGHT;
/// Number of tiles the atlas can hold.
pub const DEBUG_VIEW_TILE_COUNT: usize = (DEBUG_VIEW_COLUMNS * DEBUG_VIEW_ROWS) as usize;

/// Render-stage buffer to display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugView {
    /// No debug stage; show the normal rendered frame.
    #[default]
    Off,
    /// HDR scene color before post-processing.
    SceneColor,
    /// Scene depth buffer.
    Depth,
    /// Deferred G-buffer albedo and ambient occlusion.
    GbufferAlbedo,
    /// Deferred G-buffer octahedral normal.
    GbufferNormal,
    /// Deferred G-buffer roughness and metallic channels.
    GbufferMaterial,
    /// Deferred G-buffer emissive target.
    GbufferEmissive,
    /// Tiled light-culling count heat map.
    LightGrid,
    /// Bloom mip selected by the renderer's debug bloom mip.
    Bloom,
    /// Screen-space positional-light glare buffer.
    Glare,
    /// Volumetric froxel slice.
    Volumetrics,
    /// Screen-space reflection hit coverage.
    Reflections,
    /// Stored specular IBL term subtracted by reflections.
    ReflectionDelta,
    /// Analytic/generated environment specular radiance.
    EnvironmentSpecular,
    /// Mirrored planar reflection target.
    PlanarReflection,
    /// Directional/spot shadow map layer.
    ShadowMap,
    /// Point-light shadow cube face.
    PointShadowMap,
    /// Temporal anti-aliasing resolved HDR color.
    TaaColor,
    /// Temporal anti-aliasing history color.
    TaaHistory,
    /// SMAA edge-detection mask.
    SmaaEdges,
    /// SMAA blending-weight target.
    SmaaBlend,
    /// FXAA input color target.
    FxaaInput,
}

/// One displayable colour channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugChannel {
    /// Red channel.
    Red,
    /// Green channel.
    Green,
    /// Blue channel.
    Blue,
    /// Alpha channel, displayed as luminance.
    Alpha,
}

impl DebugChannel {
    /// All four channels in RGBA order.
    pub const ALL: [Self; 4] = [Self::Red, Self::Green, Self::Blue, Self::Alpha];

    /// Single-letter label for the channel.
    /// Human-readable name of the stage used in the debug UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
            Self::Alpha => "A",
        }
    }

    /// Channel index in the `0..4` RGBA order.
    pub const fn index(self) -> usize {
        match self {
            Self::Red => 0,
            Self::Green => 1,
            Self::Blue => 2,
            Self::Alpha => 3,
        }
    }

    /// Bit used by [`DebugChannels`].
    pub const fn bit(self) -> u8 {
        1 << self.index()
    }
}

/// Set of colour channels blended into a debug view.
///
/// Selected RGB channels keep their own colour; a selected alpha channel is
/// added as luminance so it stays visible when combined with RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DebugChannels(u8);

impl DebugChannels {
    /// Red channel only.
    pub const RED: Self = Self(1 << 0);
    /// Green channel only.
    pub const GREEN: Self = Self(1 << 1);
    /// Blue channel only.
    pub const BLUE: Self = Self(1 << 2);
    /// Alpha channel only.
    pub const ALPHA: Self = Self(1 << 3);
    /// Red, green, and blue channels together.
    pub const RGB: Self = Self(0b0111);
    /// All four channels.
    pub const ALL: Self = Self(0b1111);

    /// Whether `channel` is included in this mask.
    pub const fn contains(self, channel: DebugChannel) -> bool {
        self.0 & channel.bit() != 0
    }

    /// Returns a copy with `channel` set or cleared.
    pub const fn with(self, channel: DebugChannel, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | channel.bit())
        } else {
            Self(self.0 & !channel.bit())
        }
    }

    /// Shader bit mask; see `debug_view_color.wgsl`.
    pub const fn bits(self) -> u32 {
        self.0 as u32
    }
}

impl Default for DebugChannels {
    fn default() -> Self {
        Self::RGB
    }
}

impl DebugView {
    /// Every selectable value, including [`Self::Off`].
    pub const ALL: [Self; 22] = [
        Self::Off,
        Self::SceneColor,
        Self::Depth,
        Self::GbufferAlbedo,
        Self::GbufferNormal,
        Self::GbufferMaterial,
        Self::GbufferEmissive,
        Self::LightGrid,
        Self::Bloom,
        Self::Glare,
        Self::Volumetrics,
        Self::Reflections,
        Self::ReflectionDelta,
        Self::EnvironmentSpecular,
        Self::PlanarReflection,
        Self::ShadowMap,
        Self::PointShadowMap,
        Self::TaaColor,
        Self::TaaHistory,
        Self::SmaaEdges,
        Self::SmaaBlend,
        Self::FxaaInput,
    ];

    /// Stages drawn in the pipeline overview, in tile order.
    pub const TILES: [Self; 21] = [
        Self::SceneColor,
        Self::Depth,
        Self::GbufferAlbedo,
        Self::GbufferNormal,
        Self::GbufferMaterial,
        Self::GbufferEmissive,
        Self::LightGrid,
        Self::Bloom,
        Self::Glare,
        Self::Volumetrics,
        Self::Reflections,
        Self::ReflectionDelta,
        Self::EnvironmentSpecular,
        Self::PlanarReflection,
        Self::ShadowMap,
        Self::PointShadowMap,
        Self::TaaColor,
        Self::TaaHistory,
        Self::SmaaEdges,
        Self::SmaaBlend,
        Self::FxaaInput,
    ];

    /// Human-readable name of the stage used in the debug UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::SceneColor => "Scene color",
            Self::Depth => "Depth",
            Self::GbufferAlbedo => "G-buffer albedo",
            Self::GbufferNormal => "G-buffer normal",
            Self::GbufferMaterial => "G-buffer rough/metal",
            Self::GbufferEmissive => "G-buffer emissive",
            Self::LightGrid => "Light grid",
            Self::Bloom => "Bloom",
            Self::Glare => "Light glare",
            Self::Volumetrics => "Volumetrics",
            Self::Reflections => "Reflection coverage",
            Self::ReflectionDelta => "Reflection delta",
            Self::EnvironmentSpecular => "Environment specular",
            Self::PlanarReflection => "Planar reflection",
            Self::ShadowMap => "Shadow map",
            Self::PointShadowMap => "Point shadow map",
            Self::TaaColor => "TAA color",
            Self::TaaHistory => "TAA history",
            Self::SmaaEdges => "SMAA edges",
            Self::SmaaBlend => "SMAA blend",
            Self::FxaaInput => "FXAA input",
        }
    }

    /// Short label used on the overview tiles.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::GbufferAlbedo => "Albedo",
            Self::GbufferNormal => "Normal",
            Self::GbufferMaterial => "Rough/metal",
            Self::GbufferEmissive => "Emissive",
            Self::PointShadowMap => "Point shadow",
            Self::SmaaBlend => "SMAA blend",
            Self::FxaaInput => "FXAA input",
            Self::Reflections => "Reflections",
            Self::ReflectionDelta => "Delta",
            Self::EnvironmentSpecular => "Env specular",
            Self::PlanarReflection => "Planar",
            _ => self.label(),
        }
    }

    /// Whether this stage stores depth rather than color.
    pub fn is_depth(self) -> bool {
        matches!(self, Self::Depth | Self::ShadowMap | Self::PointShadowMap)
    }

    /// Whether [`DebugChannel`] isolates a channel for this stage.
    pub fn supports_channel(self) -> bool {
        matches!(
            self,
            Self::SceneColor
                | Self::GbufferAlbedo
                | Self::GbufferNormal
                | Self::GbufferMaterial
                | Self::GbufferEmissive
                | Self::TaaColor
                | Self::TaaHistory
                | Self::FxaaInput
                | Self::EnvironmentSpecular
                | Self::PlanarReflection
        )
    }

    /// Whether the stage stores linear radiance that benefits from an exposure
    /// curve before it is written to an LDR target.
    pub fn is_hdr(self) -> bool {
        matches!(
            self,
            Self::SceneColor
                | Self::GbufferEmissive
                | Self::Bloom
                | Self::Glare
                | Self::Volumetrics
                | Self::TaaColor
                | Self::TaaHistory
                | Self::EnvironmentSpecular
                | Self::PlanarReflection
        )
    }

    /// Whether the stage is rendered in screen space with the scene camera's
    /// aspect, so its natural display aspect is the viewport aspect rather than
    /// the texture's pixel aspect.
    pub fn uses_screen_aspect(self) -> bool {
        !matches!(self, Self::ShadowMap | Self::PointShadowMap)
    }

    /// Whether the stage has its own aspect and must be letterboxed when the
    /// target aspect differs.
    pub fn needs_letterbox(self) -> bool {
        matches!(self, Self::ShadowMap | Self::PointShadowMap)
    }

    /// Tile index in [`Self::TILES`], or `None` for [`Self::Off`].
    pub fn tile_index(self) -> Option<usize> {
        Self::TILES.iter().position(|stage| *stage == self)
    }

    /// Normalised atlas UV rect for this stage's tile.
    pub fn tile_uv(self) -> Option<[f32; 4]> {
        let index = self.tile_index()? as u32;
        let column = index % DEBUG_VIEW_COLUMNS;
        let row = index / DEBUG_VIEW_COLUMNS;
        let width = DEBUG_VIEW_ATLAS_WIDTH as f32;
        let height = DEBUG_VIEW_ATLAS_HEIGHT as f32;
        // Inset by half a texel so the UI's linear sampler cannot bleed the
        // neighbouring tile into this one.
        let x0 = (column * DEBUG_VIEW_TILE_WIDTH) as f32 + 0.5;
        let y0 = (row * DEBUG_VIEW_TILE_HEIGHT) as f32 + 0.5;
        let x1 = ((column + 1) * DEBUG_VIEW_TILE_WIDTH) as f32 - 0.5;
        let y1 = ((row + 1) * DEBUG_VIEW_TILE_HEIGHT) as f32 - 0.5;
        Some([x0 / width, y0 / height, x1 / width, y1 / height])
    }

    /// Shader mode for a colour stage, matching `debug_view_color.wgsl`.
    fn shader_mode(self) -> u32 {
        match self {
            Self::GbufferNormal => 1,
            Self::GbufferMaterial => 2,
            Self::ReflectionDelta => 3,
            Self::Reflections => 4,
            _ => 0,
        }
    }
}

const COLOR_WGSL: &str = include_str!("debug_view_color.wgsl");
const DEPTH_WGSL: &str = include_str!("debug_view_depth.wgsl");
const GRID_WGSL: &str = include_str!("debug_view_grid.wgsl");
const VOLUME_WGSL: &str = include_str!("debug_view_volume.wgsl");
const DEPTH_RANGE_WGSL: &str = include_str!("debug_depth_range.wgsl");

/// Bytes reserved for one tile's uniform parameters.
const PARAMS_BYTES: u64 = 32;
/// Reset value for a tile's depth range storage.
const DEPTH_RANGE_BYTES: u64 = 16;
/// Extra parameter/range slots used by the fullscreen view, so it never shares
/// a buffer with an atlas tile recorded in the same frame.
const FULLSCREEN_SLOT: usize = DEBUG_VIEW_TILE_COUNT;

/// Buffer passed to a tile pipeline.
pub(crate) enum DebugTileSource<'a> {
    /// Sampled with the colour pipeline.
    Color { view: &'a TextureView },
    /// Sampled with the depth pipeline. `crop` keeps only the rendered region
    /// of a partially filled shadow layer.
    Depth { view: &'a TextureView, crop: f32 },
    /// Tiled light counts rendered as a heat map.
    Grid {
        counts: &'a Buffer,
        tiles_x: u32,
        tiles_y: u32,
        max_lights: u32,
    },
    /// One slice of the 3D volumetric froxel grid.
    Volume { view: &'a TextureView },
}

/// One stage drawn into the atlas.
pub(crate) struct DebugTile<'a> {
    pub stage: DebugView,
    pub source: DebugTileSource<'a>,
}

pub(crate) struct DebugViewRenderer {
    color_pipeline: RenderPipeline,
    depth_pipeline: RenderPipeline,
    grid_pipeline: RenderPipeline,
    volume_pipeline: RenderPipeline,
    depth_range_pipeline: ComputePipeline,
    depth_smooth_pipeline: ComputePipeline,
    color_layout: BindGroupLayout,
    depth_layout: BindGroupLayout,
    grid_layout: BindGroupLayout,
    volume_layout: BindGroupLayout,
    depth_range_layout: BindGroupLayout,
    params: Vec<Buffer>,
    depth_range: Vec<Buffer>,
    #[allow(dead_code)]
    atlas: Texture,
    atlas_view: TextureView,
}

impl DebugViewRenderer {
    pub fn new(device: &Device, target_format: wgpu::TextureFormat) -> Self {
        let color_module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::DebugViewColorShader"),
            source: ShaderSource::Wgsl(COLOR_WGSL.into()),
        });
        let depth_module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::DebugViewDepthShader"),
            source: ShaderSource::Wgsl(DEPTH_WGSL.into()),
        });
        let grid_module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::DebugViewGridShader"),
            source: ShaderSource::Wgsl(GRID_WGSL.into()),
        });
        let volume_module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::DebugViewVolumeShader"),
            source: ShaderSource::Wgsl(VOLUME_WGSL.into()),
        });
        let depth_range_module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::DebugViewDepthRangeShader"),
            source: ShaderSource::Wgsl(DEPTH_RANGE_WGSL.into()),
        });

        let uniform_entry = || BindGroupLayoutEntry {
            binding: 1,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };

        let color_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::DebugViewColorLayout"),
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
                uniform_entry(),
            ],
        });
        let depth_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::DebugViewDepthLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform_entry(),
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let grid_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::DebugViewGridLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                uniform_entry(),
            ],
        });
        let volume_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::DebugViewVolumeLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform_entry(),
            ],
        });
        let depth_range_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::DebugViewDepthRangeLayout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Depth,
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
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

        let depth_range_pipeline_layout =
            device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("Ignit::DebugViewDepthRangePipelineLayout"),
                bind_group_layouts: &[Some(&depth_range_layout)],
                immediate_size: 0,
            });
        let color_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::DebugViewColorPipelineLayout"),
            bind_group_layouts: &[Some(&color_layout)],
            immediate_size: 0,
        });
        let depth_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::DebugViewDepthPipelineLayout"),
            bind_group_layouts: &[Some(&depth_layout)],
            immediate_size: 0,
        });
        let grid_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::DebugViewGridPipelineLayout"),
            bind_group_layouts: &[Some(&grid_layout)],
            immediate_size: 0,
        });
        let volume_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::DebugViewVolumePipelineLayout"),
            bind_group_layouts: &[Some(&volume_layout)],
            immediate_size: 0,
        });

        let pipeline = |label, layout, module| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(ColorTargetState {
                        format: target_format,
                        blend: Some(wgpu::BlendState::REPLACE),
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
                multisample: Default::default(),
                cache: None,
                multiview_mask: None,
            })
        };

        let atlas = device.create_texture(&TextureDescriptor {
            label: Some("Ignit::DebugViewAtlas"),
            size: Extent3d {
                width: DEBUG_VIEW_ATLAS_WIDTH,
                height: DEBUG_VIEW_ATLAS_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: target_format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas.create_view(&TextureViewDescriptor::default());

        let mut params = Vec::with_capacity(FULLSCREEN_SLOT + 1);
        let mut depth_range = Vec::with_capacity(FULLSCREEN_SLOT + 1);
        for _ in 0..=FULLSCREEN_SLOT {
            params.push(device.create_buffer(&BufferDescriptor {
                label: Some("Ignit::DebugViewParams"),
                size: PARAMS_BYTES,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            depth_range.push(device.create_buffer(&BufferDescriptor {
                label: Some("Ignit::DebugViewDepthRange"),
                size: DEPTH_RANGE_BYTES,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }

        Self {
            color_pipeline: pipeline(
                "Ignit::DebugViewColorPipeline",
                &color_pipeline_layout,
                &color_module,
            ),
            depth_pipeline: pipeline(
                "Ignit::DebugViewDepthPipeline",
                &depth_pipeline_layout,
                &depth_module,
            ),
            grid_pipeline: pipeline(
                "Ignit::DebugViewGridPipeline",
                &grid_pipeline_layout,
                &grid_module,
            ),
            volume_pipeline: pipeline(
                "Ignit::DebugViewVolumePipeline",
                &volume_pipeline_layout,
                &volume_module,
            ),
            depth_range_pipeline: device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some("Ignit::DebugViewDepthRangePipeline"),
                layout: Some(&depth_range_pipeline_layout),
                module: &depth_range_module,
                entry_point: Some("cs_reduce"),
                compilation_options: Default::default(),
                cache: None,
            }),
            depth_smooth_pipeline: device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some("Ignit::DebugViewDepthSmoothPipeline"),
                layout: Some(&depth_range_pipeline_layout),
                module: &depth_range_module,
                entry_point: Some("cs_smooth"),
                compilation_options: Default::default(),
                cache: None,
            }),
            color_layout,
            depth_layout,
            grid_layout,
            volume_layout,
            depth_range_layout,
            params,
            depth_range,
            atlas,
            atlas_view,
        }
    }

    /// Atlas texture sampled by the UI pipeline overview.
    pub fn atlas_view(&self) -> &TextureView {
        &self.atlas_view
    }

    /// Records one stage covering the whole target.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        encoder: &mut CommandEncoder,
        device: &Device,
        queue: &Queue,
        target_view: &TextureView,
        stage: DebugView,
        source: DebugTileSource<'_>,
        exposure: f32,
        channels: DebugChannels,
        slice: u32,
        scene_aspect: f32,
        composite: crate::renderer::SurfaceComposite,
    ) {
        self.prepare_source(
            encoder,
            device,
            queue,
            FULLSCREEN_SLOT,
            stage,
            &source,
            exposure,
            channels,
            slice,
            if stage.needs_letterbox() {
                scene_aspect
            } else {
                0.0
            },
            if stage.uses_screen_aspect() {
                scene_aspect
            } else {
                0.0
            },
        );

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Ignit::DebugView"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: Operations {
                    // The tonemap already cleared everything outside the scene
                    // viewport; only the viewport is overwritten here.
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        composite.apply(&mut pass);
        self.draw(&mut pass, device, FULLSCREEN_SLOT, &source);
        pass.draw(0..3, 0..1);
    }

    /// Records the pipeline overview into the stage atlas.
    #[allow(clippy::too_many_arguments)]
    pub fn record_tiles(
        &self,
        encoder: &mut CommandEncoder,
        device: &Device,
        queue: &Queue,
        tiles: &[DebugTile<'_>],
        exposure: f32,
        channels: DebugChannels,
        slice: u32,
        scene_aspect: f32,
        clear: [f64; 4],
    ) {
        let prepared = tiles
            .iter()
            .filter_map(|tile| {
                tile.stage
                    .tile_index()
                    .map(|index| (index, tile.stage, &tile.source))
            })
            .collect::<Vec<_>>();

        for (index, stage, source) in &prepared {
            self.prepare_source(
                encoder,
                device,
                queue,
                *index,
                *stage,
                source,
                exposure,
                channels,
                slice,
                DEBUG_VIEW_TILE_WIDTH as f32 / DEBUG_VIEW_TILE_HEIGHT as f32,
                if stage.uses_screen_aspect() {
                    scene_aspect
                } else {
                    0.0
                },
            );
        }

        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Ignit::DebugViewAtlas"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &self.atlas_view,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(wgpu::Color {
                        r: clear[0],
                        g: clear[1],
                        b: clear[2],
                        a: clear[3],
                    }),
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        for (index, _stage, source) in &prepared {
            let column = *index as u32 % DEBUG_VIEW_COLUMNS;
            let row = *index as u32 / DEBUG_VIEW_COLUMNS;
            pass.set_viewport(
                (column * DEBUG_VIEW_TILE_WIDTH) as f32,
                (row * DEBUG_VIEW_TILE_HEIGHT) as f32,
                DEBUG_VIEW_TILE_WIDTH as f32,
                DEBUG_VIEW_TILE_HEIGHT as f32,
                0.0,
                1.0,
            );
            self.draw(&mut pass, device, *index, source);
            pass.draw(0..3, 0..1);
        }
    }

    /// Writes one tile's uniform block and records its depth-range pre-pass.
    ///
    /// All buffer writes and compute passes must land before the tile render
    /// pass, because they target buffers the tile shaders read.
    #[allow(clippy::too_many_arguments)]
    fn prepare_source(
        &self,
        encoder: &mut CommandEncoder,
        device: &Device,
        queue: &Queue,
        slot: usize,
        stage: DebugView,
        source: &DebugTileSource<'_>,
        exposure: f32,
        channels: DebugChannels,
        slice: u32,
        tile_aspect: f32,
        source_aspect: f32,
    ) {
        match source {
            DebugTileSource::Grid {
                tiles_x,
                tiles_y,
                max_lights,
                ..
            } => {
                let mut bytes = [0u8; PARAMS_BYTES as usize];
                bytes[0..4].copy_from_slice(&tiles_x.to_le_bytes());
                bytes[4..8].copy_from_slice(&tiles_y.to_le_bytes());
                bytes[8..12].copy_from_slice(&max_lights.to_le_bytes());
                queue.write_buffer(&self.params[slot], 0, &bytes);
            }
            DebugTileSource::Depth { view, crop } => {
                let exposure = if stage.is_hdr() { exposure } else { 0.0 };
                let channels = if stage.supports_channel() {
                    channels
                } else {
                    DebugChannels::RGB
                };
                let bytes = tile_params(
                    exposure,
                    channels,
                    slice,
                    stage.shader_mode(),
                    *crop,
                    tile_aspect,
                    source_aspect,
                );
                queue.write_buffer(&self.params[slot], 0, &bytes);

                // Reset the range, then sample the depth buffer on a coarse
                // grid so the tile can stretch the scene's actual depth range.
                let mut reset = [0u8; DEPTH_RANGE_BYTES as usize];
                reset[..4].copy_from_slice(&u32::MAX.to_le_bytes());
                queue.write_buffer(&self.depth_range[slot], 0, &reset);

                let bind_group = device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Ignit::DebugViewDepthRangeBindGroup"),
                    layout: &self.depth_range_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: BindingResource::TextureView(view),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::Buffer(
                                self.depth_range[slot].as_entire_buffer_binding(),
                            ),
                        },
                    ],
                });

                let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                    label: Some("Ignit::DebugViewDepthRange"),
                    ..Default::default()
                });
                pass.set_pipeline(&self.depth_range_pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.dispatch_workgroups(32, 32, 1);
                pass.set_pipeline(&self.depth_smooth_pipeline);
                pass.dispatch_workgroups(1, 1, 1);
            }
            DebugTileSource::Color { .. } | DebugTileSource::Volume { .. } => {
                let exposure = if stage.is_hdr() { exposure } else { 0.0 };
                let channels = if stage.supports_channel() {
                    channels
                } else {
                    DebugChannels::RGB
                };
                let bytes = tile_params(
                    exposure,
                    channels,
                    slice,
                    stage.shader_mode(),
                    1.0,
                    tile_aspect,
                    source_aspect,
                );
                queue.write_buffer(&self.params[slot], 0, &bytes);
            }
        }
    }

    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        device: &Device,
        slot: usize,
        source: &DebugTileSource<'_>,
    ) {
        match source {
            DebugTileSource::Color { view } => {
                pass.set_pipeline(&self.color_pipeline);
                let bind_group = device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Ignit::DebugViewColorBindGroup"),
                    layout: &self.color_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: BindingResource::TextureView(view),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::Buffer(
                                self.params[slot].as_entire_buffer_binding(),
                            ),
                        },
                    ],
                });
                pass.set_bind_group(0, &bind_group, &[]);
            }
            DebugTileSource::Depth { view, .. } => {
                pass.set_pipeline(&self.depth_pipeline);
                let bind_group = device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Ignit::DebugViewDepthBindGroup"),
                    layout: &self.depth_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: BindingResource::TextureView(view),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::Buffer(
                                self.params[slot].as_entire_buffer_binding(),
                            ),
                        },
                        BindGroupEntry {
                            binding: 2,
                            resource: BindingResource::Buffer(
                                self.depth_range[slot].as_entire_buffer_binding(),
                            ),
                        },
                    ],
                });
                pass.set_bind_group(0, &bind_group, &[]);
            }
            DebugTileSource::Grid { counts, .. } => {
                pass.set_pipeline(&self.grid_pipeline);
                let bind_group = device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Ignit::DebugViewGridBindGroup"),
                    layout: &self.grid_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: BindingResource::Buffer(counts.as_entire_buffer_binding()),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::Buffer(
                                self.params[slot].as_entire_buffer_binding(),
                            ),
                        },
                    ],
                });
                pass.set_bind_group(0, &bind_group, &[]);
            }
            DebugTileSource::Volume { view } => {
                pass.set_pipeline(&self.volume_pipeline);
                let bind_group = device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Ignit::DebugViewVolumeBindGroup"),
                    layout: &self.volume_layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: BindingResource::TextureView(view),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::Buffer(
                                self.params[slot].as_entire_buffer_binding(),
                            ),
                        },
                    ],
                });
                pass.set_bind_group(0, &bind_group, &[]);
            }
        }
    }
}

/// Packs the uniform block shared by the colour, depth, and volume pipelines.
///
/// Layout matches `DebugParams` in the debug shaders:
/// `exposure`, `channel`, `slice`, `crop`, `tile_aspect`, `mode`, then padding.
#[allow(clippy::too_many_arguments)]
fn tile_params(
    exposure: f32,
    channels: DebugChannels,
    slice: u32,
    mode: u32,
    crop: f32,
    tile_aspect: f32,
    source_aspect: f32,
) -> [u8; PARAMS_BYTES as usize] {
    let mut bytes = [0u8; PARAMS_BYTES as usize];
    bytes[0..4].copy_from_slice(&exposure.to_le_bytes());
    bytes[4..8].copy_from_slice(&channels.bits().to_le_bytes());
    bytes[8..12].copy_from_slice(&slice.to_le_bytes());
    bytes[12..16].copy_from_slice(&crop.to_le_bytes());
    bytes[16..20].copy_from_slice(&tile_aspect.to_le_bytes());
    bytes[20..24].copy_from_slice(&mode.to_le_bytes());
    bytes[24..28].copy_from_slice(&source_aspect.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_debug_view_has_a_distinct_label() {
        let mut labels = DebugView::ALL
            .iter()
            .map(|view| view.label())
            .collect::<Vec<_>>();
        labels.sort_unstable();
        labels.dedup();

        assert_eq!(labels.len(), DebugView::ALL.len());
    }

    #[test]
    fn only_depth_views_select_the_depth_pipeline() {
        assert!(DebugView::Depth.is_depth());
        assert!(DebugView::ShadowMap.is_depth());
        assert!(DebugView::PointShadowMap.is_depth());
        for view in DebugView::ALL.into_iter().filter(|view| {
            !matches!(
                *view,
                DebugView::Depth | DebugView::ShadowMap | DebugView::PointShadowMap
            )
        }) {
            assert!(!view.is_depth());
        }
    }

    #[test]
    fn only_off_is_outside_the_atlas() {
        for view in DebugView::ALL {
            assert_eq!(
                view.tile_index().is_none(),
                view == DebugView::Off,
                "{} tile index",
                view.label()
            );
        }
    }

    #[test]
    fn tile_indices_are_unique_and_in_bounds() {
        assert!(DebugView::TILES.len() <= DEBUG_VIEW_TILE_COUNT);
        let mut indices = DebugView::TILES
            .iter()
            .map(|stage| stage.tile_index().expect("tile index"))
            .collect::<Vec<_>>();
        indices.sort_unstable();
        indices.dedup();
        assert_eq!(indices.len(), DebugView::TILES.len());
        assert!(indices.iter().all(|index| *index < DEBUG_VIEW_TILE_COUNT));
    }

    #[test]
    fn tile_uvs_cover_distinct_regions_inside_the_atlas() {
        let mut rects: Vec<[f32; 4]> = Vec::new();
        for stage in DebugView::TILES {
            let rect = stage.tile_uv().expect("tile uv");
            assert!(rect[0] >= 0.0 && rect[1] >= 0.0);
            assert!(rect[2] <= 1.0 && rect[3] <= 1.0);
            assert!(rect[0] < rect[2] && rect[1] < rect[3]);
            for other in &rects {
                let overlap = rect[0] < other[2]
                    && rect[2] > other[0]
                    && rect[1] < other[3]
                    && rect[3] > other[1];
                assert!(!overlap, "{} overlaps another tile", stage.label());
            }
            rects.push(rect);
        }
    }

    #[test]
    fn channel_bits_match_the_shader_mask() {
        for (index, channel) in DebugChannel::ALL.iter().enumerate() {
            assert_eq!(channel.index(), index);
            assert_eq!(channel.bit(), 1 << index);
        }
        assert_eq!(DebugChannels::default(), DebugChannels::RGB);
        assert!(DebugChannels::ALL.contains(DebugChannel::Alpha));
        assert_eq!(
            DebugChannels::RGB.with(DebugChannel::Alpha, true),
            DebugChannels::ALL
        );
        assert!(!DebugChannels::RGB.contains(DebugChannel::Alpha));
    }
}
