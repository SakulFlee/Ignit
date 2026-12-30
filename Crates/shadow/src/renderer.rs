use std::collections::HashMap;
use std::num::NonZero;
use std::sync::{Arc, Weak};

use cgmath::{Deg, InnerSpace, Matrix4, Point3, Rad, SquareMatrix, Vector3, Vector4};
use wgpu::{
    BindGroup, BindGroupLayout, CompareFunction, DepthStencilState, Device, MultisampleState,
    PipelineLayoutDescriptor, PolygonMode, PrimitiveState, Queue, RenderPipeline,
    RenderPipelineDescriptor, SamplerDescriptor, ShaderStages, TextureFormat, TextureView,
    TextureViewDimension, VertexState,
};

use ignit_camera::Frustum;
use ignit_material_shader::{AlphaMode, ShaderProgram};
use ignit_math::{ortho_wgpu, perspective_wgpu};
use ignit_model::Model;
use ignit_texture::Texture;
use ignit_vertex::Vertex;

use super::{
    MAX_CUBE_SHADOW_RESOLUTION, SHADOW_TYPE_DIRECTIONAL_CASCADE, SHADOW_TYPE_POINT,
    SHADOW_TYPE_SPOT, ShadowGpuData, ShadowLightInfo, ShadowSlotData,
};

const SHADOW_DEPTH_SHADER: &str = include_str!("shadow_depth.wgsl");

/// Result of a single cascade computation.
struct CascadeInfo {
    vp: Matrix4<f32>,
    split_depth: f32,
    blend_start: f32,
    texel_world_scale: f32,
}

struct ShadowPipelineEntry {
    program: Weak<ShaderProgram>,
    pipeline: Arc<RenderPipeline>,
}

/// Which projection a shadow pass is rendering with.
///
/// Point-light cube faces flip Y in their projection while spot lights and
/// directional cascades do not. Flipping Y flips the screen-space winding, so
/// the two families need different front-face declarations to cull the same
/// geometric side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShadowProjection {
    TwoD,
    Cube,
}

struct DepthPipelines {
    two_d: RenderPipeline,
    cube: RenderPipeline,
    two_sided: RenderPipeline,
}

const POINT_LIGHT_FAR: f32 = 20.0;
const POINT_LIGHT_NEAR: f32 = 0.1;
/// Spot shadow map clip planes. The far plane is intentionally tight:
/// beyond ~50 units the spot attenuation is already negligible
/// (1/distance² at 50 units = 1/2500), so capturing geometry that far
/// eats depth precision for no visual gain.  A generous near plane
/// avoids the worst non-linearity right at the light source.
const SPOT_SHADOW_FAR: f32 = 50.0;
const SPOT_SHADOW_NEAR: f32 = 1.0;
/// Fraction of each directional cascade that fades into the next cascade.
const CASCADE_BLEND_FRACTION: f32 = 0.1;

const CUBE_FACE_DIRECTIONS: [(Vector3<f32>, Vector3<f32>); 6] = [
    (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)), // +X
    (Vector3::new(-1.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0)), // -X
    (Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),  // +Y
    (Vector3::new(0.0, -1.0, 0.0), Vector3::new(0.0, 0.0, -1.0)), // -Y
    (Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, -1.0, 0.0)), // +Z
    (Vector3::new(0.0, 0.0, -1.0), Vector3::new(0.0, -1.0, 0.0)), // -Z
];

/// Manages shadow map rendering: depth texture array, uniform buffer, sampler, and depth pipeline.
pub struct ShadowRenderer {
    depth_texture: Texture,
    layer_count: u32,
    layer_views: Vec<TextureView>,
    max_slots: u32,
    resolution: u32,
    /// Cube faces are smaller than the 2D array and capped per point light.
    cube_resolution: u32,
    /// Cube depth texture array for point light shadows.
    cube_depth_texture: Texture,
    cube_count: u32,
    cube_face_views: Vec<TextureView>,
    slot_data_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// Comparison sampler for point light cube shadows.
    cube_sampler: wgpu::Sampler,
    depth_pipeline_2d: RenderPipeline,
    depth_pipeline_cube: RenderPipeline,
    depth_pipeline_two_sided: RenderPipeline,
    depth_bind_group_layout: BindGroupLayout,
    /// Material shadow pipelines keyed by shader-program identity.
    shadow_pipelines: HashMap<u64, ShadowPipelineEntry>,
    /// Per-slot matrix buffer (dynamic offset), reused every frame.
    matrix_buffer: wgpu::Buffer,
    /// Bind group for per-slot matrix (dynamic offset).
    matrix_bind_group: BindGroup,
    /// Stride per slot in the matrix buffer (aligned to min_uniform_buffer_offset_alignment).
    slot_stride: u64,
    gpu_data: ShadowGpuData,
    /// Bumped whenever the shadow textures are reallocated, invalidating
    /// bind groups that reference them.
    generation: u64,
}

impl ShadowRenderer {
    /// Creates a renderer with a 2D depth array and a six-face cube depth array.
    ///
    /// `max_slots` caps the number of shadow slots per frame and `resolution`
    /// sets the 2D shadow map size; cube faces are clamped to
    /// [`MAX_CUBE_SHADOW_RESOLUTION`]. Both arrays start at their minimum size
    /// and grow on demand during [`Self::render`].
    pub fn new(device: &Device, queue: &Queue, max_slots: u32, resolution: u32) -> Self {
        let initial_layers = 1u32; // min 1 layer (wgpu req.), grows on demand
        let cube_resolution = resolution.clamp(1, MAX_CUBE_SHADOW_RESOLUTION);

        let depth_texture = Self::create_depth_array_texture(device, resolution, initial_layers);
        let layer_views = Self::create_layer_views(&depth_texture, initial_layers);

        let initial_gpu = ShadowGpuData::new();
        let slot_data_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Shadow Slot Data Buffer"),
            size: std::mem::size_of::<ShadowGpuData>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Initialize with cascade_count = 0 so first frame doesn't read garbage
        queue.write_buffer(&slot_data_buffer, 0, initial_gpu.as_bytes());

        // Linear filtering on a comparison sampler gives bilinear PCF per tap.
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Shadow Map Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            compare: Some(CompareFunction::LessEqual),
            anisotropy_clamp: 1,
            border_color: None,
        });

        // Point light cube shadow array (initially 1 cube = 6 layers)
        let cube_depth_texture = Self::create_cube_depth_texture(device, cube_resolution, 1);
        let cube_face_views = Self::create_cube_face_views(&cube_depth_texture, 1);
        let cube_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Shadow Cube Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            compare: Some(CompareFunction::LessEqual),
            anisotropy_clamp: 1,
            border_color: None,
        });

        let (depth_pipelines, depth_bind_group_layout) = Self::create_depth_pipelines(device);

        // Per-slot matrix buffer (dynamic offset)
        let alignment = device.limits().min_uniform_buffer_offset_alignment;
        let slot_stride = alignment.max(64) as u64;
        let matrix_buffer_size = slot_stride * max_slots as u64 * 6;
        let matrix_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Shadow Per-Slot Matrix Buffer"),
            size: matrix_buffer_size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let matrix_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Shadow Depth Matrix Bind Group"),
            layout: &depth_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &matrix_buffer,
                    offset: 0,
                    size: NonZero::new(64),
                }),
            }],
        });

        Self {
            depth_texture,
            layer_count: initial_layers,
            layer_views,
            max_slots,
            resolution,
            cube_resolution,
            cube_depth_texture,
            cube_count: 1,
            cube_face_views,
            slot_data_buffer,
            sampler,
            cube_sampler,
            depth_pipeline_2d: depth_pipelines.two_d,
            depth_pipeline_cube: depth_pipelines.cube,
            depth_pipeline_two_sided: depth_pipelines.two_sided,
            depth_bind_group_layout,
            shadow_pipelines: HashMap::new(),
            matrix_buffer,
            matrix_bind_group,
            slot_stride,
            gpu_data: ShadowGpuData::new(),
            generation: 0,
        }
    }

    fn create_depth_array_texture(device: &Device, resolution: u32, layers: u32) -> Texture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Shadow Depth Array"),
            size: wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::D2Array),
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("Shadow Depth Array View"),
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });

        let dummy_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Shadow Depth Array Dummy Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        Texture::from_existing(texture, view, dummy_sampler, TextureViewDimension::D2Array)
    }

    fn create_layer_views(texture: &Texture, layers: u32) -> Vec<TextureView> {
        (0..layers)
            .map(|layer| {
                texture.texture().create_view(&wgpu::TextureViewDescriptor {
                    label: Some("Shadow Layer View"),
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect()
    }

    fn create_cube_face_views(texture: &Texture, cubes: u32) -> Vec<TextureView> {
        (0..cubes * 6)
            .map(|face_layer| {
                texture.texture().create_view(&wgpu::TextureViewDescriptor {
                    label: Some("Shadow Cube Face View"),
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: face_layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect()
    }

    fn create_cube_depth_texture(device: &Device, resolution: u32, cubes: u32) -> Texture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Shadow Cube Depth Array"),
            size: wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: cubes * 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::CubeArray),
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("Shadow Cube Depth Array View"),
            dimension: Some(TextureViewDimension::CubeArray),
            ..Default::default()
        });

        let dummy_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Shadow Cube Depth Array Dummy Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        Texture::from_existing(
            texture,
            view,
            dummy_sampler,
            TextureViewDimension::CubeArray,
        )
    }

    fn create_depth_pipelines(device: &Device) -> (DepthPipelines, BindGroupLayout) {
        let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Shadow Depth Shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_DEPTH_SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Shadow Depth Bind Group Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Shadow Depth Pipeline Layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let create =
            |label: &'static str, front_face: wgpu::FrontFace, cull_mode: Option<wgpu::Face>| {
                device.create_render_pipeline(&RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: VertexState {
                        module: &shader_module,
                        entry_point: Some("entrypoint_vertex"),
                        buffers: &[
                            Some(Vertex::complex_vertex_buffer_layout_descriptor()),
                            Some(ignit_instance::Instance::vertex_buffer_layout_descriptor()),
                        ],
                        compilation_options: Default::default(),
                    },
                    fragment: None,
                    depth_stencil: Some(DepthStencilState {
                        format: TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(CompareFunction::LessEqual),
                        stencil: Default::default(),
                        bias: wgpu::DepthBiasState {
                            constant: 0,
                            slope_scale: 0.0,
                            clamp: 0.0,
                        },
                    }),
                    primitive: PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        strip_index_format: None,
                        front_face,
                        cull_mode,
                        unclipped_depth: false,
                        polygon_mode: PolygonMode::Fill,
                        conservative: false,
                    },
                    multisample: MultisampleState::default(),
                    cache: None,
                    multiview_mask: None,
                })
            };

        // Spot lights and directional cascades keep the engine's Y
        // orientation, so culling front faces matches the material pipelines.
        let two_d = create(
            "Shadow Depth Pipeline 2D",
            wgpu::FrontFace::Ccw,
            Some(wgpu::Face::Front),
        );
        // Point-light cube faces flip Y, which flips the winding. Declaring CW
        // as front keeps the same geometric side as the 2D pass.
        let cube = create(
            "Shadow Depth Pipeline Cube",
            wgpu::FrontFace::Cw,
            Some(wgpu::Face::Front),
        );
        // Open surfaces are single-layer, so they have to block light from
        // both sides.
        let two_sided = create(
            "Shadow Depth Pipeline Two-Sided",
            wgpu::FrontFace::Ccw,
            None,
        );

        (
            DepthPipelines {
                two_d,
                cube,
                two_sided,
            },
            bind_group_layout,
        )
    }

    /// Render all shadow maps for the current frame.
    ///
    /// `camera_perspective_view_proj` is the camera's combined perspective × view matrix.
    /// `camera_near` / `camera_far` are the camera's clip planes (for cascade splits).
    ///
    /// `dirty_set` contains `light_store_index` values for lights whose shadows
    /// need re-rendering this frame. Lights NOT in the set reuse their existing
    /// depth data from the previous frame (no rendering, slot data preserved).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        models: &[Arc<Model>],
        shadow_lights: &[ShadowLightInfo],
        camera_perspective_view_proj: &Matrix4<f32>,
        camera_near: f32,
        camera_far: f32,
        device: &Device,
        queue: &Queue,
        dirty_set: &std::collections::HashSet<u32>,
        pcf_taps: u32,
    ) {
        let prev_gpu_data = self.gpu_data;
        self.gpu_data = ShadowGpuData::new();
        // header[1] carries the comparison-tap count used by PBR shading.
        self.gpu_data.header[1] = pcf_taps.max(1);

        // Pre-compute needed texture capacities BEFORE the render loop to
        // avoid mid-loop reallocations that silently discard previously-rendered
        // depth data (e.g. a cube texture reallocation dropping cube 0).
        let mut needed_cubes = 0u32;
        let mut needed_layers = 0u32;
        let mut needed_cube_resolution = 0u32;
        for light in shadow_lights {
            if !light.caster.enabled {
                continue;
            }
            match light.light_type {
                0 => {
                    needed_cubes += 1;
                    needed_cube_resolution = needed_cube_resolution
                        .max(light.caster.resolution.clamp(1, MAX_CUBE_SHADOW_RESOLUTION));
                }
                1 => needed_layers += light.caster.cascade_count.max(1),
                2 => needed_layers += 1,
                _ => {}
            }
        }
        let cube_resolution = if needed_cubes > 0 {
            needed_cube_resolution.max(1)
        } else {
            self.cube_resolution
        };
        let cube_resolution_changed = cube_resolution != self.cube_resolution;
        let grew_cubes = needed_cubes > self.cube_count;
        let grew_layers = needed_layers > self.layer_count;
        let force_all_dirty = grew_cubes || grew_layers || cube_resolution_changed;
        if force_all_dirty {
            self.generation = self.generation.wrapping_add(1);
        }

        if cube_resolution_changed {
            self.ensure_cube_resolution(device, cube_resolution);
        }
        if needed_cubes > 0 {
            self.ensure_cubes(device, needed_cubes);
        }
        if needed_layers > 0 {
            self.ensure_layers(device, needed_layers);
        }

        self.ensure_shadow_pipelines(models, device);

        let mut slot_index = 0u32;
        let mut layer_index = 0u32;
        let mut cube_index = 0u32;
        let mut matrix_index = 0u32;
        let matrix_buf_size = self.slot_stride * self.max_slots as u64 * 6;
        let mut matrix_bytes = vec![0u8; matrix_buf_size as usize];
        // Maps shadow slot -> index into the matrix buffer (point lights
        // consume 6 matrix entries, everything else 1).
        let mut slot_matrix_offsets: Vec<u32> = Vec::with_capacity(self.max_slots as usize);

        for light in shadow_lights {
            if !light.caster.enabled {
                continue;
            }
            if slot_index >= self.max_slots {
                log::warn!(
                    "Shadow slot limit ({}) reached, dropping remaining lights",
                    self.max_slots
                );
                break;
            }

            let is_dirty = dirty_set.contains(&light.light_store_index) || force_all_dirty;

            match light.light_type {
                0 => {
                    // Point light — cube shadow map (6 faces)
                    if !is_dirty {
                        // Clean: preserve previous slot data, skip rendering
                        if slot_index < self.max_slots {
                            self.gpu_data.slots[slot_index as usize] =
                                prev_gpu_data.slots[slot_index as usize];
                        }
                        slot_matrix_offsets.push(matrix_index);
                        slot_index += 1;
                        cube_index += 1;
                        matrix_index += 6;
                        continue;
                    }
                    if slot_index >= self.max_slots {
                        break;
                    }
                    let my_cube = cube_index;

                    let pos = Point3::new(light.position.x, light.position.y, light.position.z);
                    let far_plane = POINT_LIGHT_FAR;
                    let near_plane = POINT_LIGHT_NEAR;
                    let shadow_type = SHADOW_TYPE_POINT;
                    let face_mats = Self::point_light_face_matrices(pos, near_plane, far_plane);

                    slot_matrix_offsets.push(matrix_index);

                    for (face, mat) in face_mats.iter().enumerate() {
                        let off = (matrix_index as usize + face) * self.slot_stride as usize;
                        let vp_bytes = matrix_to_bytes(mat);
                        let end = (off + 64).min(matrix_bytes.len());
                        matrix_bytes[off..end].copy_from_slice(&vp_bytes[..end - off]);
                    }

                    let mut slot_data = ShadowSlotData {
                        light_view_proj: [[0.0; 4]; 4],
                        shadow_type,
                        layer_index: my_cube,
                        cascade_split_depth: far_plane,
                        bias: light.caster.bias,
                        light_index: light.light_store_index,
                        near_plane,
                        resolution: self.cube_resolution,
                        uv_scale: 1.0,
                        cascade_blend_start: far_plane,
                        texel_world_scale: 2.0 / self.cube_resolution.max(1) as f32,
                        padding: [0.0; 2],
                    };
                    slot_data.light_view_proj[3] =
                        [light.position.x, light.position.y, light.position.z, 1.0];
                    self.gpu_data.slots[slot_index as usize] = slot_data;

                    for face in 0..6 {
                        let face_layer = my_cube * 6 + face;
                        let face_view = &self.cube_face_views[face_layer as usize];

                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("Shadow Cube Face Render Pass"),
                            color_attachments: &[],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: face_view,
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(1.0),
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        });

                        let matrix_offset = ((matrix_index as usize + face as usize) as u64
                            * self.slot_stride) as u32;
                        let frustum =
                            Frustum::from_view_projection_matrix(&face_mats[face as usize]);
                        self.draw_shadow_models(
                            &mut pass,
                            models,
                            matrix_offset,
                            Some(&frustum),
                            ShadowProjection::Cube,
                        );
                    }

                    slot_index += 1;
                    cube_index += 1;
                    matrix_index += 6;
                }
                1 => {
                    // Directional light → CSM
                    if !is_dirty {
                        let cascade_count = light.caster.cascade_count.max(1);
                        for _ in 0..cascade_count {
                            if slot_index < self.max_slots {
                                self.gpu_data.slots[slot_index as usize] =
                                    prev_gpu_data.slots[slot_index as usize];
                                // Preserve previous frame's VP matrix
                                let vp_bytes = matrix_to_bytes(&Matrix4::from(
                                    prev_gpu_data.slots[slot_index as usize].light_view_proj,
                                ));
                                let off = matrix_index as usize * self.slot_stride as usize;
                                matrix_bytes[off..off + 64].copy_from_slice(&vp_bytes);
                            }
                            slot_matrix_offsets.push(matrix_index);
                            slot_index += 1;
                            layer_index += 1;
                            matrix_index += 1;
                        }
                        continue;
                    }
                    let (resolution, uv_scale) =
                        Self::slot_resolution(light.caster.resolution, self.resolution);
                    let cascades = compute_csm_cascades(
                        camera_perspective_view_proj,
                        light.direction,
                        camera_near,
                        camera_far,
                        light.caster.cascade_count.max(1),
                        light.caster.cascade_split_lambda,
                        resolution,
                    );

                    for cascade in &cascades {
                        if slot_index >= self.max_slots {
                            break;
                        }
                        self.gpu_data.slots[slot_index as usize] = ShadowSlotData {
                            light_view_proj: cascade.vp.into(),
                            shadow_type: SHADOW_TYPE_DIRECTIONAL_CASCADE,
                            layer_index,
                            cascade_split_depth: cascade.split_depth,
                            bias: light.caster.bias,
                            light_index: light.light_store_index,
                            near_plane: 0.1,
                            resolution,
                            uv_scale,
                            cascade_blend_start: cascade.blend_start,
                            texel_world_scale: cascade.texel_world_scale,
                            padding: [0.0; 2],
                        };

                        slot_matrix_offsets.push(matrix_index);
                        let offset = matrix_index as u64 * self.slot_stride;
                        let vp_bytes = matrix_to_bytes(&cascade.vp);
                        matrix_bytes[offset as usize..offset as usize + 64]
                            .copy_from_slice(&vp_bytes);

                        slot_index += 1;
                        layer_index += 1;
                        matrix_index += 1;
                    }
                }
                2 => {
                    // Spot light — single perspective depth map.
                    if !is_dirty {
                        if slot_index < self.max_slots {
                            self.gpu_data.slots[slot_index as usize] =
                                prev_gpu_data.slots[slot_index as usize];
                            // Preserve previous frame's VP matrix
                            let vp_bytes = matrix_to_bytes(&Matrix4::from(
                                prev_gpu_data.slots[slot_index as usize].light_view_proj,
                            ));
                            let off = matrix_index as usize * self.slot_stride as usize;
                            matrix_bytes[off..off + 64].copy_from_slice(&vp_bytes);
                        }
                        slot_matrix_offsets.push(matrix_index);
                        slot_index += 1;
                        layer_index += 1;
                        matrix_index += 1;
                        continue;
                    }
                    let vp = Self::spot_light_vp(
                        light.position,
                        light.direction,
                        light.outer_cone_angle,
                        SPOT_SHADOW_NEAR,
                        SPOT_SHADOW_FAR,
                    );
                    let (resolution, uv_scale) =
                        Self::slot_resolution(light.caster.resolution, self.resolution);
                    let texel_world_scale =
                        Self::spot_texel_world_scale(light.outer_cone_angle, resolution);

                    self.gpu_data.slots[slot_index as usize] = ShadowSlotData {
                        light_view_proj: vp.into(),
                        shadow_type: SHADOW_TYPE_SPOT,
                        layer_index,
                        cascade_split_depth: SPOT_SHADOW_FAR,
                        bias: light.caster.bias,
                        light_index: light.light_store_index,
                        near_plane: SPOT_SHADOW_NEAR,
                        resolution,
                        uv_scale,
                        cascade_blend_start: SPOT_SHADOW_FAR,
                        texel_world_scale,
                        padding: [0.0; 2],
                    };
                    slot_matrix_offsets.push(matrix_index);
                    let off = matrix_index as usize * self.slot_stride as usize;
                    matrix_bytes[off..off + 64].copy_from_slice(&matrix_to_bytes(&vp));
                    slot_index += 1;
                    layer_index += 1;
                    matrix_index += 1;
                }
                _ => {}
            }
        }

        // Build the per-light lookup once per frame instead of scanning all
        // slots for every shaded fragment.
        self.gpu_data.rebuild_light_lookup(slot_index);

        // Upload slot data
        queue.write_buffer(&self.slot_data_buffer, 0, self.gpu_data.as_bytes());

        // Upload per-slot matrices
        queue.write_buffer(&self.matrix_buffer, 0, &matrix_bytes);

        // Render each slot that targets the 2D depth array
        // (directional cascades + spot lights; point lights rendered inline above).
        // Clean slots (not in dirty_set) are skipped — their depth data from the
        // previous frame is preserved without re-rendering.
        for i in 0..slot_index {
            let slot = &self.gpu_data.slots[i as usize];
            if slot.shadow_type == SHADOW_TYPE_POINT {
                continue;
            }
            if !dirty_set.contains(&slot.light_index) {
                continue;
            }

            log::trace!(
                "Depth pass slot {}: type={} layer={} models={}",
                i,
                if slot.shadow_type == SHADOW_TYPE_DIRECTIONAL_CASCADE {
                    "CSM"
                } else {
                    "SPOT"
                },
                slot.layer_index,
                models.len(),
            );

            let layer_view = &self.layer_views[slot.layer_index as usize];
            let light_view_proj = Matrix4::from(slot.light_view_proj);
            let frustum = Frustum::from_view_projection_matrix(&light_view_proj);

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Shadow Map Render Pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: layer_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Lower-resolution lights rasterize into the top-left viewport of
            // their layer; the shader scales UVs and the PCF kernel to match.
            let resolution = slot.resolution.clamp(1, self.resolution);
            pass.set_viewport(0.0, 0.0, resolution as f32, resolution as f32, 0.0, 1.0);

            let matrix_offset = (slot_matrix_offsets[i as usize] as u64 * self.slot_stride) as u32;
            self.draw_shadow_models(
                &mut pass,
                models,
                matrix_offset,
                Some(&frustum),
                ShadowProjection::TwoD,
            );
        }
    }

    fn ensure_shadow_pipelines(&mut self, models: &[Arc<Model>], device: &Device) {
        let depth_layout = self.depth_bind_group_layout.clone();
        self.shadow_pipelines
            .retain(|_, entry| entry.program.strong_count() > 0);

        for model in models {
            for material in model.materials() {
                if !material.cast_shadows()
                    || material.alpha_mode() == AlphaMode::Opaque
                    || !material.has_shadow_variant()
                    || material.bind_group().is_none()
                {
                    continue;
                }

                let program_id = material.program().id();
                if self.shadow_pipelines.contains_key(&program_id) {
                    continue;
                }
                if let Some(pipeline) = material.create_shadow_pipeline(&depth_layout, device) {
                    self.shadow_pipelines.insert(
                        program_id,
                        ShadowPipelineEntry {
                            program: Arc::downgrade(material.program_arc()),
                            pipeline: Arc::new(pipeline),
                        },
                    );
                }
            }
        }
    }

    fn draw_shadow_models(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        models: &[Arc<Model>],
        matrix_offset: u32,
        frustum: Option<&Frustum>,
        projection: ShadowProjection,
    ) {
        for model in models {
            if let Some(frustum) = frustum {
                let bounds = model.instance_bounds();
                if !bounds.is_empty()
                    && !bounds.iter().any(|bound| {
                        frustum.intersects_sphere(
                            &Point3::new(bound[0], bound[1], bound[2]),
                            bound[3].max(0.0),
                        )
                    })
                {
                    continue;
                }
            }

            // Open surfaces cannot be culled by side: a plane or disk still
            // blocks light from whichever side the light reaches it.
            let depth_pipeline = if model.mesh().is_open() {
                &self.depth_pipeline_two_sided
            } else {
                match projection {
                    ShadowProjection::TwoD => &self.depth_pipeline_2d,
                    ShadowProjection::Cube => &self.depth_pipeline_cube,
                }
            };

            pass.set_vertex_buffer(0, model.vertex_buffer().slice(..));
            pass.set_vertex_buffer(1, model.instance_buffer().slice(..));
            pass.set_index_buffer(
                model.mesh().index_buffer().slice(..),
                wgpu::IndexFormat::Uint32,
            );

            for material in model.materials() {
                if !material.cast_shadows() {
                    continue;
                }

                let shadow_pipeline = if material.alpha_mode() != AlphaMode::Opaque
                    && material.bind_group().is_some()
                {
                    self.shadow_pipelines
                        .get(&material.program().id())
                        .map(|entry| entry.pipeline.clone())
                } else {
                    None
                };

                if let Some(pipeline) = shadow_pipeline {
                    pass.set_pipeline(pipeline.as_ref());
                    if let Some(bind_group) = material.bind_group() {
                        pass.set_bind_group(0, bind_group, &[]);
                        pass.set_bind_group(1, &self.matrix_bind_group, &[matrix_offset]);
                    }
                } else {
                    pass.set_pipeline(depth_pipeline);
                    pass.set_bind_group(0, &self.matrix_bind_group, &[matrix_offset]);
                }

                pass.draw_indexed(0..model.mesh().index_count(), 0, 0..model.instance_count());
            }
        }
    }

    // --- Accessors ---

    /// The 2D shadow map depth array texture (cascades and spot lights).
    pub fn depth_texture(&self) -> &Texture {
        &self.depth_texture
    }

    /// Number of layers currently allocated in the shadow map array.
    pub fn layer_count(&self) -> u32 {
        self.layer_count
    }

    /// Per-layer 2D depth views of the shadow map array.
    pub fn layer_views(&self) -> &[TextureView] {
        &self.layer_views
    }

    /// Per-face depth views of the point-light cube shadow array.
    pub fn cube_face_views(&self) -> &[TextureView] {
        &self.cube_face_views
    }

    /// Uniform buffer holding the [`ShadowGpuData`] payload uploaded each frame.
    pub fn slot_data_buffer(&self) -> &wgpu::Buffer {
        &self.slot_data_buffer
    }

    /// Resource generation, bumped when the shadow textures are reallocated.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Comparison sampler for the 2D shadow map array.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// The point-light cube shadow map depth array texture.
    pub fn cube_depth_texture(&self) -> &Texture {
        &self.cube_depth_texture
    }

    /// Comparison sampler for the point-light cube shadow array.
    pub fn cube_sampler(&self) -> &wgpu::Sampler {
        &self.cube_sampler
    }

    /// Current per-slot shadow data and light lookup uploaded to the GPU.
    pub fn gpu_data(&self) -> &ShadowGpuData {
        &self.gpu_data
    }

    /// The 2D (spot light and directional cascade) depth pipeline.
    pub fn depth_pipeline(&self) -> &RenderPipeline {
        &self.depth_pipeline_2d
    }

    /// Bind group layout for the per-slot matrix uniform used by depth pipelines.
    pub fn depth_bind_group_layout(&self) -> &BindGroupLayout {
        &self.depth_bind_group_layout
    }

    /// Ensure the depth array has at least `needed` layers.
    pub fn ensure_layers(&mut self, device: &Device, needed: u32) {
        if needed <= self.layer_count {
            return;
        }
        let new_layers = needed.max(self.layer_count * 2).min(self.max_slots);
        self.depth_texture = Self::create_depth_array_texture(device, self.resolution, new_layers);
        self.layer_views = Self::create_layer_views(&self.depth_texture, new_layers);
        self.layer_count = new_layers;
    }

    /// Ensure the cube depth array was allocated at `resolution`.
    pub fn ensure_cube_resolution(&mut self, device: &Device, resolution: u32) {
        let resolution = resolution.clamp(1, MAX_CUBE_SHADOW_RESOLUTION);
        if resolution == self.cube_resolution {
            return;
        }
        self.cube_resolution = resolution;
        self.cube_depth_texture =
            Self::create_cube_depth_texture(device, resolution, self.cube_count);
        self.cube_face_views =
            Self::create_cube_face_views(&self.cube_depth_texture, self.cube_count);
    }

    /// Ensure the cube depth array has at least `needed` cubes.
    pub fn ensure_cubes(&mut self, device: &Device, needed: u32) {
        if needed <= self.cube_count {
            return;
        }
        let new_cubes = needed.max(self.cube_count * 2).min(self.max_slots);
        self.cube_depth_texture =
            Self::create_cube_depth_texture(device, self.cube_resolution, new_cubes);
        self.cube_face_views = Self::create_cube_face_views(&self.cube_depth_texture, new_cubes);
        self.cube_count = new_cubes;
    }

    /// Clamp a caster's requested 2D resolution to the layer array and return
    /// the UV scale that maps its full frustum into the rendered viewport.
    fn slot_resolution(requested: u32, array_resolution: u32) -> (u32, f32) {
        let array_resolution = array_resolution.max(1);
        let resolution = requested.clamp(1, array_resolution);
        (resolution, resolution as f32 / array_resolution as f32)
    }

    /// Upload current GPU data to the uniform buffer.
    pub fn upload(&self, queue: &Queue) {
        queue.write_buffer(&self.slot_data_buffer, 0, self.gpu_data.as_bytes());
    }
}

// ---------------------------------------------------------------------------
// CSM Helpers
// ---------------------------------------------------------------------------

/// Compute the 8 corners of the view frustum in world space from the
/// inverse of the combined perspective × view matrix.
///
/// Uses the wgpu clip convention: the near plane is at z_ndc = 0.
fn compute_frustum_corners_world(inv_view_proj: &Matrix4<f32>) -> [Point3<f32>; 8] {
    let corners_ndc = [
        Vector4::new(-1.0, -1.0, 0.0, 1.0),
        Vector4::new(1.0, -1.0, 0.0, 1.0),
        Vector4::new(-1.0, 1.0, 0.0, 1.0),
        Vector4::new(1.0, 1.0, 0.0, 1.0),
        Vector4::new(-1.0, -1.0, 1.0, 1.0),
        Vector4::new(1.0, -1.0, 1.0, 1.0),
        Vector4::new(-1.0, 1.0, 1.0, 1.0),
        Vector4::new(1.0, 1.0, 1.0, 1.0),
    ];

    let mut world = [Point3::new(0.0, 0.0, 0.0); 8];
    for (i, ndc) in corners_ndc.iter().enumerate() {
        let clip = inv_view_proj * ndc;
        world[i] = Point3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
    }
    world
}

/// Snap a light-space center coordinate to the shadow-map texel grid.
fn snap_cascade_center(center: f32, extent: f32, resolution: u32) -> f32 {
    if extent <= 1.0e-5 {
        return center;
    }
    let texel = extent / resolution.max(1) as f32;
    (center / texel).round() * texel
}

/// Compute CSM cascade splits using the practical split scheme.
/// Blends between uniform and logarithmic splits.
///
/// `resolution` is the shadow-map size used by the caster. Cascade bounds are
/// snapped to whole texels so translating the camera does not slide the depth
/// map sub-texel each frame.
fn compute_csm_cascades(
    camera_view_proj: &Matrix4<f32>,
    light_direction: Vector3<f32>,
    near: f32,
    far: f32,
    cascade_count: u32,
    lambda: f32,
    resolution: u32,
) -> Vec<CascadeInfo> {
    let inv = camera_view_proj.invert().unwrap_or(Matrix4::identity());
    let frustum_corners = compute_frustum_corners_world(&inv);
    let depth_span = (far - near).max(f32::EPSILON);

    // Compute split depths
    let mut split_depths = vec![near];
    for i in 1..cascade_count {
        let i_f = i as f32;
        let n = cascade_count as f32;

        // Logarithmic split
        let log_split = near * (far / near).powf(i_f / n);
        // Uniform split
        let uniform_split = near + (far - near) * (i_f / n);
        // Blend
        let d = lambda * log_split + (1.0 - lambda) * uniform_split;
        split_depths.push(d);
    }
    split_depths.push(far);

    let light_dir = light_direction.normalize();
    let light_up = if light_dir.y.abs() < 0.9 {
        Vector3::unit_y()
    } else {
        Vector3::unit_z()
    };
    let light_right = light_dir.cross(light_up).normalize();
    let light_up_actual = light_right.cross(light_dir).normalize();

    let mut cascades = Vec::with_capacity(cascade_count as usize);

    for i in 0..cascade_count as usize {
        let d_min = split_depths[i];
        let d_max = split_depths[i + 1];

        // Interpolate frustum edges at the cascade boundaries. The edges run
        // from the near plane to the far plane, so the interpolation parameter
        // is based on the view-depth range, not raw depth.
        let t_min = ((d_min - near) / depth_span).clamp(0.0, 1.0);
        let t_max = ((d_max - near) / depth_span).clamp(0.0, 1.0);
        let near_corners = interpolate_frustum_edges(&frustum_corners, t_min);
        let far_corners = interpolate_frustum_edges(&frustum_corners, t_max);

        // Build the bounding box in light space.
        let mut min_bb = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut max_bb = Vector3::new(f32::MIN, f32::MIN, f32::MIN);

        for corner in near_corners.iter().chain(far_corners.iter()) {
            let rel = Vector3::new(corner.x, corner.y, corner.z);
            let lx = light_right.dot(rel);
            let ly = light_up_actual.dot(rel);
            let lz = light_dir.dot(rel);

            min_bb.x = min_bb.x.min(lx);
            max_bb.x = max_bb.x.max(lx);
            min_bb.y = min_bb.y.min(ly);
            max_bb.y = max_bb.y.max(ly);
            min_bb.z = min_bb.z.min(lz);
            max_bb.z = max_bb.z.max(lz);
        }

        let raw_width = (max_bb.x - min_bb.x).max(1.0e-4);
        let raw_height = (max_bb.y - min_bb.y).max(1.0e-4);
        // Pad each side by one texel so snapping the center and sampling the
        // neighbouring cascade near a split cannot land on the map border.
        let resolution_f = resolution.max(1) as f32;
        let width = raw_width + 2.0 * (raw_width / resolution_f);
        let height = raw_height + 2.0 * (raw_height / resolution_f);
        let center_x = snap_cascade_center((min_bb.x + max_bb.x) * 0.5, width, resolution);
        let center_y = snap_cascade_center((min_bb.y + max_bb.y) * 0.5, height, resolution);
        let half_width = width * 0.5;
        let half_height = height * 0.5;

        let slice_depth = (max_bb.z - min_bb.z).max(0.0);
        let scene_scale = width.max(height).max(slice_depth).max(1.0);
        // Put the orthographic light far enough upstream to include casters
        // standing in front of the cascade slice.
        let upstream_margin = scene_scale * 4.0;
        let far_depth = upstream_margin + slice_depth + 0.1;

        // Reconstruct the light-space center in world space, then move it
        // upstream so the view looks along +light_dir.
        let upstream_z = min_bb.z - upstream_margin;
        let light_pos = Point3::new(
            light_right.x * center_x + light_up_actual.x * center_y + light_dir.x * upstream_z,
            light_right.y * center_x + light_up_actual.y * center_y + light_dir.y * upstream_z,
            light_right.z * center_x + light_up_actual.z * center_y + light_dir.z * upstream_z,
        );
        let view = Matrix4::look_at_rh(light_pos, light_pos + light_dir, light_up_actual);

        // The view is centered on the snapped light-space center, so the
        // orthographic bounds are relative to that center. Y is flipped in the
        // shader sampling, not the projection.
        let proj = ortho_wgpu(
            -half_width,
            half_width,
            -half_height,
            half_height,
            0.0,
            far_depth,
            false,
        );

        let blend_span = (d_max - d_min) * CASCADE_BLEND_FRACTION;
        cascades.push(CascadeInfo {
            vp: proj * view,
            split_depth: d_max,
            blend_start: d_max - blend_span,
            texel_world_scale: width.max(height) / resolution_f,
        });
    }

    cascades
}

/// Interpolate frustum edges from near (t=0) to far (t=1).
fn interpolate_frustum_edges(corners: &[Point3<f32>; 8], t: f32) -> [Point3<f32>; 4] {
    [
        Point3::new(
            corners[0].x + (corners[4].x - corners[0].x) * t,
            corners[0].y + (corners[4].y - corners[0].y) * t,
            corners[0].z + (corners[4].z - corners[0].z) * t,
        ),
        Point3::new(
            corners[1].x + (corners[5].x - corners[1].x) * t,
            corners[1].y + (corners[5].y - corners[1].y) * t,
            corners[1].z + (corners[5].z - corners[1].z) * t,
        ),
        Point3::new(
            corners[2].x + (corners[6].x - corners[2].x) * t,
            corners[2].y + (corners[6].y - corners[2].y) * t,
            corners[2].z + (corners[6].z - corners[2].z) * t,
        ),
        Point3::new(
            corners[3].x + (corners[7].x - corners[3].x) * t,
            corners[3].y + (corners[7].y - corners[3].y) * t,
            corners[3].z + (corners[7].z - corners[3].z) * t,
        ),
    ]
}

impl ShadowRenderer {
    /// Vertical field of view of a spot shadow map in radians.
    fn spot_shadow_fov(outer_cone_angle: f32) -> f32 {
        (outer_cone_angle * 2.0 * 1.02).clamp(0.05, 2.96)
    }

    /// World-space size of one spot-shadow texel per unit of receiver distance.
    fn spot_texel_world_scale(outer_cone_angle: f32, resolution: u32) -> f32 {
        let half_fov = Self::spot_shadow_fov(outer_cone_angle) * 0.5;
        2.0 * half_fov.tan() / resolution.max(1) as f32
    }

    /// Compute the view-projection matrix for a spot light shadow map.
    ///
    /// A single perspective projection covering exactly the outer cone of the
    /// light, rendered into one layer of the 2D shadow depth array. Uses the
    /// wgpu clip convention with a Y flip so the shader can sample the map
    /// with `ndc.xy * 0.5 + 0.5`.
    fn spot_light_vp(
        position: Vector3<f32>,
        direction: Vector3<f32>,
        outer_cone_angle: f32,
        near: f32,
        far: f32,
    ) -> Matrix4<f32> {
        let dir = if direction.magnitude2() > 1e-12 {
            direction.normalize()
        } else {
            Vector3::new(0.0, -1.0, 0.0)
        };
        let up = if dir.y.abs() < 0.99 {
            Vector3::unit_y()
        } else {
            Vector3::unit_x()
        };
        let pos = Point3::new(position.x, position.y, position.z);
        let view = Matrix4::look_at_rh(pos, pos + dir, up);
        let fov = Rad(Self::spot_shadow_fov(outer_cone_angle));
        let proj = perspective_wgpu(fov, 1.0, near, far, false);
        proj * view
    }

    /// Compute the 6 face view-projection matrices for a cube shadow map.
    fn point_light_face_matrices(
        position: Point3<f32>,
        near_plane: f32,
        far_plane: f32,
    ) -> [Matrix4<f32>; 6] {
        // wgpu clip convention; Y flip matches the cube-face framebuffer layout.
        let proj = perspective_wgpu(Rad::from(Deg(90.0)), 1.0, near_plane, far_plane, true);
        let mut mats = [Matrix4::identity(); 6];
        for (i, &(dir, up)) in CUBE_FACE_DIRECTIONS.iter().enumerate() {
            let target = position + dir;
            let view = Matrix4::look_at_rh(position, target, up);
            mats[i] = proj * view;
        }
        mats
    }
}

/// Convert a Matrix4<f32> to 64 bytes for GPU upload.
fn matrix_to_bytes(matrix: &Matrix4<f32>) -> [u8; 64] {
    // cgmath Matrix4 is column-major: components accessed as .x, .y, .z, .w
    // where .x is the first column (Vector4 of rows), and x.x is row 0 col 0.
    // WGSL expects column-major, so we just flatten columns in order.
    let mut bytes = [0u8; 64];
    let cols = [matrix.x, matrix.y, matrix.z, matrix.w];
    for (col_idx, col) in cols.iter().enumerate() {
        let row_data = [col.x, col.y, col.z, col.w];
        for (row_idx, val) in row_data.iter().enumerate() {
            let offset = (col_idx * 4 + row_idx) * 4;
            bytes[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_slot(requested: u32, array: u32, expected: u32, expected_scale: f32) {
        let (resolution, scale) = ShadowRenderer::slot_resolution(requested, array);
        assert_eq!(resolution, expected);
        assert!(
            (scale - expected_scale).abs() < 1e-6,
            "expected scale {expected_scale}, got {scale}"
        );
    }

    #[test]
    fn slot_resolution_clamps_and_scales() {
        assert_slot(512, 2048, 512, 0.25);
        assert_slot(1024, 2048, 1024, 0.5);
        assert_slot(2048, 2048, 2048, 1.0);
        assert_slot(4096, 2048, 2048, 1.0);
        assert_slot(0, 2048, 1, 1.0 / 2048.0);
        assert_slot(512, 0, 1, 1.0);
    }

    #[test]
    fn spot_texel_scale_follows_the_cone_fov() {
        let scale = ShadowRenderer::spot_texel_world_scale(0.44, 1024);
        let expected = 2.0 * (0.44_f32 * 1.02).tan() / 1024.0;
        assert!((scale - expected).abs() < 1.0e-7);
    }

    #[test]
    fn cascade_center_snaps_to_texel_grid() {
        let extent = 10.0;
        let resolution = 1024;
        let texel = extent / resolution as f32;
        let snapped = snap_cascade_center(1.03, extent, resolution);
        let texels = snapped / texel;
        assert!((texels - texels.round()).abs() < 1.0e-3);
        assert!((snapped - 1.03).abs() <= texel * 0.5 + 1.0e-5);
        assert_eq!(snap_cascade_center(1.0, 0.0, resolution), 1.0);
    }

    #[test]
    fn cascades_cover_their_frustum_slices() {
        let near = 0.1_f32;
        let far = 100.0_f32;
        let view = Matrix4::look_at_rh(
            Point3::new(0.0, 3.0, 12.0),
            Point3::new(0.0, 2.0, 0.0),
            Vector3::unit_y(),
        );
        let proj = perspective_wgpu(Rad::from(Deg(60.0)), 16.0 / 9.0, near, far, false);
        let view_proj = proj * view;
        let cascades = compute_csm_cascades(
            &view_proj,
            Vector3::new(0.0, -0.6, -0.8),
            near,
            far,
            4,
            0.75,
            1024,
        );

        let inv = view_proj.invert().unwrap();
        let corners = compute_frustum_corners_world(&inv);
        let span = far - near;
        let mut previous_split = near;
        for cascade in &cascades {
            assert!(cascade.blend_start < cascade.split_depth);
            let t_min = ((previous_split - near) / span).clamp(0.0, 1.0);
            let t_max = ((cascade.split_depth - near) / span).clamp(0.0, 1.0);
            let near_corners = interpolate_frustum_edges(&corners, t_min);
            let far_corners = interpolate_frustum_edges(&corners, t_max);
            for corner in near_corners.iter().chain(far_corners.iter()) {
                let clip = cascade.vp * Vector4::new(corner.x, corner.y, corner.z, 1.0);
                let ndc = Vector3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
                assert!(
                    ndc.x >= -1.001
                        && ndc.x <= 1.001
                        && ndc.y >= -1.001
                        && ndc.y <= 1.001
                        && ndc.z >= -0.001
                        && ndc.z <= 1.001,
                    "corner outside cascade clip space: {ndc:?}"
                );
            }
            previous_split = cascade.split_depth;
        }
    }
}
