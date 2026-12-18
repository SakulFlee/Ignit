//! Scene reflection probe for off-screen SSR fallback.
//!
//! A single cube map captured from the active camera position supplies the
//! radiance for reflection rays that leave the screen or point behind the
//! camera. Screen-space hits still use the full-resolution deferred scene;
//! the probe only fills the directions SSR cannot see.

use cgmath::{Matrix4, Point3, Vector3};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, ColorTargetState, ColorWrites, CommandEncoder, Device,
    Extent3d, FilterMode, FragmentState, LoadOp, MipmapFilterMode, Operations,
    PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerDescriptor,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, Texture, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};

use ignit_camera::{Camera, CameraDescriptor, CameraProjection};

/// Edge length of each probe face at mip level zero.
///
/// A 90° face at 512 texels has roughly 5.7 texels per degree. The generated
/// mip chain is essential for curved mirrors, where a screen pixel can cover a
/// much larger angular footprint than a single probe texel.
pub(crate) const REFLECTION_PROBE_RESOLUTION: u32 = 512;
const PROBE_MIP_LEVELS: u32 = 7;

/// Near plane distance for the six reflection-probe face cameras.
///
/// The probe is captured from the active camera position, which can sit very
/// close to a wall when a third-person camera is backed up against it. Keeping
/// the main camera's near distance would clip that wall out of the probe faces
/// that look toward it, letting the probe see into the next room through the
/// wall. A tighter near plane keeps the wall visible in those faces while the
/// probe still renders the same far scene.
const REFLECTION_PROBE_NEAR_PLANE: f32 = 0.01;

/// Clamps a requested probe near plane to the tight probe limit.
fn probe_near_plane(near: f32) -> f32 {
    near.clamp(0.001, REFLECTION_PROBE_NEAR_PLANE)
}

/// Face camera forward directions and up hints.
///
/// These are proper rotations (no mirrored projection), so normal material
/// culling stays correct. The trace shader maps a reflection direction into the
/// same six face orientations when it samples the layered probe texture.
const FACE_DIRECTIONS: [(Vector3<f32>, Vector3<f32>); 6] = [
    (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
    (Vector3::new(-1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
    (Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
    (Vector3::new(0.0, -1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
    (Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0)),
    (Vector3::new(0.0, 0.0, -1.0), Vector3::new(0.0, 1.0, 0.0)),
];

const MIP_WGSL: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(
        f32((id << 1u) & 2u),
        f32(id & 2u),
    );
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let source_size = vec2<i32>(textureDimensions(source));
    let maximum = source_size - vec2<i32>(1);
    let source_pixel = vec2<i32>(position.xy) * 2;
    let c00 = textureLoad(source, clamp(source_pixel, vec2<i32>(0), maximum), 0).rgb;
    let c10 = textureLoad(
        source,
        clamp(source_pixel + vec2<i32>(1, 0), vec2<i32>(0), maximum),
        0,
    ).rgb;
    let c01 = textureLoad(
        source,
        clamp(source_pixel + vec2<i32>(0, 1), vec2<i32>(0), maximum),
        0,
    ).rgb;
    let c11 = textureLoad(
        source,
        clamp(source_pixel + vec2<i32>(1, 1), vec2<i32>(0), maximum),
        0,
    ).rgb;
    return vec4<f32>((c00 + c10 + c01 + c11) * 0.25, 1.0);
}
"#;

/// Persistent probe target, face views, depth target, and six face cameras.
pub(crate) struct ReflectionProbe {
    array_view: TextureView,
    face_views: Vec<TextureView>,
    mip_views: Vec<Vec<TextureView>>,
    mip_pipeline: RenderPipeline,
    mip_bind_groups: Vec<Vec<BindGroup>>,
    depth_view: TextureView,
    cameras: Vec<Camera>,
    sampler: Sampler,
    _texture: Texture,
    _depth_texture: Texture,
}

impl ReflectionProbe {
    pub(crate) fn new(device: &Device, queue: &Queue, format: TextureFormat) -> Self {
        let face_size = REFLECTION_PROBE_RESOLUTION;
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("Ignit::ReflectionProbe"),
            size: Extent3d {
                width: face_size,
                height: face_size,
                depth_or_array_layers: 6,
            },
            mip_level_count: PROBE_MIP_LEVELS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let array_view = texture.create_view(&TextureViewDescriptor {
            label: Some("Ignit::ReflectionProbeArrayView"),
            dimension: Some(TextureViewDimension::D2Array),
            array_layer_count: Some(6),
            ..Default::default()
        });

        let mip_views = (0..PROBE_MIP_LEVELS)
            .map(|mip| {
                (0..6)
                    .map(|layer| {
                        texture.create_view(&TextureViewDescriptor {
                            label: Some("Ignit::ReflectionProbeFaceView"),
                            dimension: Some(TextureViewDimension::D2),
                            base_mip_level: mip,
                            mip_level_count: Some(1),
                            base_array_layer: layer,
                            array_layer_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let face_views = mip_views[0].clone();

        let depth_texture = device.create_texture(&TextureDescriptor {
            label: Some("Ignit::ReflectionProbeDepth"),
            size: Extent3d {
                width: face_size,
                height: face_size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth_texture.create_view(&TextureViewDescriptor {
            label: Some("Ignit::ReflectionProbeDepthView"),
            ..Default::default()
        });

        let mip_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Ignit::ReflectionProbeMipShader"),
            source: ShaderSource::Wgsl(MIP_WGSL.into()),
        });
        let mip_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Ignit::ReflectionProbeMipLayout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Texture {
                    sample_type: TextureSampleType::Float { filterable: false },
                    view_dimension: TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let mip_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Ignit::ReflectionProbeMipPipelineLayout"),
            bind_group_layouts: &[Some(&mip_layout)],
            immediate_size: 0,
        });
        let mip_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Ignit::ReflectionProbeMipPipeline"),
            layout: Some(&mip_pipeline_layout),
            vertex: VertexState {
                module: &mip_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &mip_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: None,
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
        let mip_bind_groups = (1..PROBE_MIP_LEVELS)
            .map(|mip| {
                (0..6)
                    .map(|layer| {
                        device.create_bind_group(&BindGroupDescriptor {
                            label: Some("Ignit::ReflectionProbeMipBindGroup"),
                            layout: &mip_layout,
                            entries: &[BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(
                                    &mip_views[mip as usize - 1][layer],
                                ),
                            }],
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        let cameras = (0..6)
            .map(|_| Camera::from_descriptor(CameraDescriptor::default(), device, queue))
            .collect();

        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Ignit::ReflectionProbeSampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..Default::default()
        });

        Self {
            array_view,
            face_views,
            mip_views,
            mip_pipeline,
            mip_bind_groups,
            depth_view,
            cameras,
            sampler,
            _texture: texture,
            _depth_texture: depth_texture,
        }
    }

    pub(crate) fn array_view(&self) -> &TextureView {
        &self.array_view
    }

    pub(crate) fn face_view(&self, face: usize) -> &TextureView {
        &self.face_views[face]
    }

    pub(crate) fn depth_view(&self) -> &TextureView {
        &self.depth_view
    }

    pub(crate) fn sampler(&self) -> &Sampler {
        &self.sampler
    }

    pub(crate) fn camera_buffer(&self, face: usize) -> &wgpu::Buffer {
        self.cameras[face].camera_buffer()
    }

    /// View frustum for one probe face after the latest camera update.
    pub(crate) fn frustum(&self, face: usize) -> ignit_camera::Frustum {
        self.cameras[face].frustum()
    }

    /// Rewrites all six face view-projection matrices from `position`.
    pub(crate) fn update_cameras(
        &mut self,
        position: Point3<f32>,
        near: f32,
        far: f32,
        queue: &Queue,
    ) {
        let near = probe_near_plane(near);
        let far = far.max(near + 1.0);
        let projection = CameraProjection::Perspective {
            fovy: 90.0,
            aspect: 1.0,
        }
        .projection_matrix(near, far);
        for (camera, (direction, up)) in self.cameras.iter_mut().zip(FACE_DIRECTIONS) {
            let view = Matrix4::look_to_rh(position, direction, up);
            camera.write_view_projection(position, view, projection, 2.2, queue);
        }
    }

    /// Downsamples the six rendered faces into the probe mip chain.
    pub(crate) fn generate_mips(&self, encoder: &mut CommandEncoder) {
        for mip in 1..PROBE_MIP_LEVELS {
            let bind_groups = &self.mip_bind_groups[mip as usize - 1];
            let targets = &self.mip_views[mip as usize];
            for layer in 0..6 {
                let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("RenderPass::ReflectionProbeMip"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &targets[layer],
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(wgpu::Color::BLACK),
                            store: StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.mip_pipeline);
                pass.set_bind_group(0, &bind_groups[layer], &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_near_plane_stays_tight_for_close_walls() {
        assert_eq!(probe_near_plane(0.1), REFLECTION_PROBE_NEAR_PLANE);
        assert_eq!(probe_near_plane(2.0), REFLECTION_PROBE_NEAR_PLANE);
        assert_eq!(probe_near_plane(0.001), 0.001);
        assert_eq!(probe_near_plane(0.0), 0.001);
    }

    #[test]
    fn probe_pipeline_mips_and_cameras_create_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut probe = ReflectionProbe::new(&device, &queue, TextureFormat::Rgba16Float);
        probe.update_cameras(Point3::new(0.0, 1.0, 0.0), 0.1, 100.0, &queue);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        probe.generate_mips(&mut encoder);
        drop(encoder.finish());
    }
}
