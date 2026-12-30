use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use cgmath::{InnerSpace, Matrix4, Point3, Vector2, Vector3};
use wgpu::{
    BindGroup, BindGroupEntry, Color, CommandEncoder, CommandEncoderDescriptor, CompareFunction,
    Device, Features, FilterMode, IndexFormat, LoadOp, Operations, Queue,
    RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor,
    SamplerDescriptor, StoreOp, TextureFormat, TextureView, TextureViewDimension,
};

use ignit_camera::{Camera, CameraDescriptor, Frustum};
use ignit_cull::CullResources;
use ignit_ecs_bridge::MAX_PLANAR_REFLECTORS;
use ignit_ibl_brdf::IblBrdf;
use ignit_material_shader::{MaterialShader, RenderQueue};
use ignit_model::Model;
use ignit_render_graph::{RenderGraph, ResourceId, TexturePool};
use ignit_shadow::{ShadowGpuData, ShadowRenderer};
use ignit_texture::Texture;
use ignit_world_environment::{GeneratedSkyParameters, WorldEnvironment};

use crate::clouds::CloudRenderer;
use crate::debug_view::{DebugChannels, DebugTile, DebugTileSource, DebugView, DebugViewRenderer};
use crate::deferred::DeferredLighting;
use crate::fxaa::Fxaa;
use crate::light_culling::LightCulling;
use crate::motion::{MOTION_DEPTH_FORMAT, MOTION_UV_FORMAT};
use crate::particles::{ParticleRenderTarget, ParticleRenderer};
use crate::reflection::{ReflectionParams, ReflectionRenderer};
use crate::reflection_probe::ReflectionProbe;
use crate::scene::{PlanarReflection, RenderScene};
use crate::smaa::{SmaaQuality, SmaaTarget};
use crate::taa::TaaTarget;
use crate::timestamp_readback::{
    GpuTimestampHistory, STAGING_SLOTS, TS_COUNT, TimestampReadbackRing,
};
use crate::timestamp_writes::TimestampWrites;
use crate::tonemap::{Tonemap, TonemapSettings};
use crate::volumetric::VolumetricRenderer;

/// Anti-aliasing mode for the 3D scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AntiAliasing {
    /// No post-process anti-aliasing.
    Off,
    /// Fast approximate anti-aliasing on the LDR output.
    #[default]
    Fxaa,
    /// LUT-based SMAA 1x.
    Smaa,
    /// Temporal anti-aliasing with per-frame camera jitter and history.
    Taa,
}

/// Fallback scene color format for the HDR intermediate target.
///
/// [`preferred_scene_color_format`] switches to `Rg11b10Ufloat` when the
/// adapter can render it, which cuts the scene-color bandwidth in half.
///
/// Bloom and glare keep this full-precision format regardless: they are
/// half-resolution and carry the smoothest gradients in the frame, so the
/// 6-bit mantissa of `Rg11b10Ufloat` shows up as contour rings around bright
/// lights at sunset.
pub const SCENE_COLOR_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// Scene color format to use for an adapter with `features`.
///
/// `Rg11b10Ufloat` halves the scene-color bandwidth, but is only a legal render
/// target when the adapter advertises `RG11B10UFLOAT_RENDERABLE`.
pub fn preferred_scene_color_format(features: Features) -> TextureFormat {
    if features.contains(Features::RG11B10UFLOAT_RENDERABLE) {
        TextureFormat::Rg11b10Ufloat
    } else {
        SCENE_COLOR_FORMAT
    }
}

/// Number of bloom levels. Level 0 is half resolution and every following
/// level halves again. `bloom.wgsl` normalizes the accumulated chain for four
/// levels, so keep the two in sync.
pub const BLOOM_MIP_LEVELS: usize = 4;

/// G-buffer target formats: albedo+AO, octahedral normal+roughness+metallic,
/// emissive.
pub const GBUFFER_COLOR_FORMATS: [TextureFormat; 3] = [
    TextureFormat::Rgba8Unorm,
    TextureFormat::Rgba8Unorm,
    TextureFormat::Rgba16Float,
];

/// Renderer passes scheduled by the frame graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ScenePass {
    Compute,
    Shadow,
    PrepareWorld,
    PlanarReflection,
    ReflectionProbe,
    Sky,
    Gbuffer,
    LightCulling,
    DeferredLighting,
    Reflections,
    ReflectionComposite,
    ClearDepth,
    Models,
    Transparent,
    Particles,
    Bloom,
    Glare,
    Clouds,
    CloudComposite,
    VolumetricInject,
    Tonemap,
    TaaMotion,
    Taa,
    Fxaa,
    Smaa,
    DebugOverview,
    DebugView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelDraw {
    /// Opaque materials that cannot be deferred. Used in hybrid mode.
    ForwardOpaque,
    /// All opaque materials. Used when deferred rendering is disabled.
    ForwardOpaqueAll,
    Transparent,
}

fn bind_and_draw_model(
    pass: &mut wgpu::RenderPass<'_>,
    model: &Model,
    material: &MaterialShader,
    world_bind_group: &BindGroup,
    cull: Option<&CullResources>,
    model_index: usize,
) {
    pass.set_bind_group(0, world_bind_group, &[]);
    pass.set_bind_group(1, material.bind_group(), &[]);
    pass.set_vertex_buffer(0, model.vertex_buffer().slice(..));

    if let Some(cr) = cull {
        let byte_off = cr.model_first_instance(model_index) as u64 * 64;
        pass.set_vertex_buffer(1, cr.filtered_instance_buffer().slice(byte_off..));
        pass.set_index_buffer(model.mesh().index_buffer().slice(..), IndexFormat::Uint32);
        pass.draw_indexed(
            0..model.mesh().index_count(),
            0,
            0..cr.visible_count(model_index),
        );
    } else {
        pass.set_vertex_buffer(1, model.instance_buffer().slice(..));
        pass.set_index_buffer(model.mesh().index_buffer().slice(..), IndexFormat::Uint32);
        pass.draw_indexed(0..model.mesh().index_count(), 0, 0..model.instance_count());
    }
}

const RES_SHADOW_MAPS: ResourceId = ResourceId::new(1);
const RES_SCENE_COLOR: ResourceId = ResourceId::new(2);
const RES_DEPTH: ResourceId = ResourceId::new(3);
const RES_ENVIRONMENT: ResourceId = ResourceId::new(4);
const RES_WORLD: ResourceId = ResourceId::new(5);
const RES_SURFACE: ResourceId = ResourceId::new(6);
const RES_POST_LDR: ResourceId = ResourceId::new(7);
const RES_GBUFFER: ResourceId = ResourceId::new(8);
const RES_LIGHT_GRID: ResourceId = ResourceId::new(9);
const RES_VOLUMETRIC: ResourceId = ResourceId::new(10);
const RES_BLOOM: ResourceId = ResourceId::new(11);
const RES_GLARE: ResourceId = ResourceId::new(12);
const RES_TAA: ResourceId = ResourceId::new(13);
const RES_REFLECTION_RAW: ResourceId = ResourceId::new(14);
const RES_SCENE_COLOR_COMPOSITE: ResourceId = ResourceId::new(15);
const RES_PLANAR_REFLECTION: ResourceId = ResourceId::new(16);
const RES_ENVIRONMENT_SPECULAR: ResourceId = ResourceId::new(17);
const RES_PLANAR_GLARE: ResourceId = ResourceId::new(18);
const RES_REFLECTION_PROBE: ResourceId = ResourceId::new(19);
const RES_CLOUDS: ResourceId = ResourceId::new(20);
const RES_SCENE_COLOR_CLOUDS: ResourceId = ResourceId::new(21);
const RES_TAA_MOTION: ResourceId = ResourceId::new(22);

/// Byte size of the deferred lighting `PlanarParams` uniform.
const PLANAR_PARAMS_SIZE: usize = 160;

/// Packs up to [`MAX_PLANAR_REFLECTORS`] reflector planes for the deferred
/// lighting pass.
///
/// Layout matches `PlanarParams` in `deferred_lighting.wgsl`: four plane
/// `vec4`s, four normal `vec4`s, one fade `vec4`, then the active plane count
/// and padding.
fn planar_params_bytes(
    planars: &[PlanarReflection],
    fade_start: f32,
    fade_end: f32,
    intensity: f32,
) -> [u8; PLANAR_PARAMS_SIZE] {
    let mut data = [0u8; PLANAR_PARAMS_SIZE];
    let count = planars.len().min(MAX_PLANAR_REFLECTORS);
    let mut write_f32 = |slot: usize, value: f32| {
        data[slot * 4..slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
    };
    for (index, planar) in planars.iter().take(count).enumerate() {
        let plane_slot = index * 4;
        write_f32(plane_slot, planar.plane_point.x);
        write_f32(plane_slot + 1, planar.plane_point.y);
        write_f32(plane_slot + 2, planar.plane_point.z);
        write_f32(plane_slot + 3, 1.0);
        let normal_slot = 16 + index * 4;
        write_f32(normal_slot, planar.plane_normal.x);
        write_f32(normal_slot + 1, planar.plane_normal.y);
        write_f32(normal_slot + 2, planar.plane_normal.z);
        write_f32(normal_slot + 3, planar.plane_tolerance);
    }
    write_f32(32, fade_start);
    write_f32(33, fade_end);
    write_f32(34, intensity);
    write_f32(35, 0.0);
    data[144..148].copy_from_slice(&(count as u32).to_le_bytes());
    data
}

/// Maximum frames a stationary probe may reuse its last capture while the
/// scene is unchanged, covering skinned animation and dynamic sky updates that
/// are not visible in the CPU scene hash.
const PROBE_IDLE_REFRESH_INTERVAL: u64 = 4;
/// Refresh interval when the scene changes but the capture position does not.
const PROBE_DYNAMIC_REFRESH_INTERVAL: u64 = 2;

/// Cheap state key for deciding whether the reflection probe must recapture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProbeCaptureState {
    position_bits: [u32; 3],
    near_bits: u32,
    far_bits: u32,
    scene_hash: u64,
}

/// Hashes the CPU-visible scene inputs that affect the probe capture.
///
/// Camera rotation is intentionally excluded: cube faces only depend on the
/// capture position, so looking around without moving can reuse the probe.
fn probe_scene_hash(scene: &RenderScene) -> u64 {
    let mut hasher = DefaultHasher::new();
    scene.light_count.hash(&mut hasher);
    scene
        .light_buffer
        .as_ref()
        .map(|buffer| Arc::as_ptr(buffer) as usize)
        .hash(&mut hasher);
    scene
        .environment
        .as_ref()
        .map(|environment| Arc::as_ptr(environment) as usize)
        .hash(&mut hasher);
    ignit_world_environment::dynamic_sky_updates().hash(&mut hasher);
    scene.glare_lights.len().hash(&mut hasher);
    for light in &scene.glare_lights {
        light.position.x.to_bits().hash(&mut hasher);
        light.position.y.to_bits().hash(&mut hasher);
        light.position.z.to_bits().hash(&mut hasher);
        light.color.x.to_bits().hash(&mut hasher);
        light.color.y.to_bits().hash(&mut hasher);
        light.color.z.to_bits().hash(&mut hasher);
        light.intensity.to_bits().hash(&mut hasher);
        light.direction.x.to_bits().hash(&mut hasher);
        light.direction.y.to_bits().hash(&mut hasher);
        light.direction.z.to_bits().hash(&mut hasher);
        light.is_spot.hash(&mut hasher);
        light.outer_cone_angle.to_bits().hash(&mut hasher);
    }
    scene.shadow_lights.len().hash(&mut hasher);
    for light in &scene.shadow_lights {
        light.light_type.hash(&mut hasher);
        light.direction.x.to_bits().hash(&mut hasher);
        light.direction.y.to_bits().hash(&mut hasher);
        light.direction.z.to_bits().hash(&mut hasher);
        light.position.x.to_bits().hash(&mut hasher);
        light.position.y.to_bits().hash(&mut hasher);
        light.position.z.to_bits().hash(&mut hasher);
        light.outer_cone_angle.to_bits().hash(&mut hasher);
        light.light_store_index.hash(&mut hasher);
    }
    scene.models.len().hash(&mut hasher);
    for model in &scene.models {
        (Arc::as_ptr(model) as usize).hash(&mut hasher);
        model.instance_count().hash(&mut hasher);
        model.instance_data().hash(&mut hasher);
    }
    hasher.finish()
}

/// Fills one probe-face cull buffer from the face frustum.
fn cull_probe_face(
    cull: &mut CullResources,
    models: &[Arc<Model>],
    frustum: &Frustum,
    camera_position: Point3<f32>,
    queue: &Queue,
) {
    cull.begin_frame();
    let mut offset = 0u32;
    for model in models {
        let bounds = model.instance_bounds();
        let instance_data = model.instance_data();
        let previous_instance_data = model.previous_instance_data();
        let instance_count = model.instance_count() as usize;
        let mut visible_indices = Vec::new();
        for (index, bound) in bounds.iter().take(instance_count).enumerate() {
            let center = Point3::new(bound[0], bound[1], bound[2]);
            if frustum.intersects_sphere(&center, bound[3]) {
                visible_indices.push(index);
            }
        }
        visible_indices.sort_by(|left, right| {
            let distance = |index: usize| {
                let Some(bound) = bounds.get(index) else {
                    return f32::INFINITY;
                };
                let dx = bound[0] - camera_position.x;
                let dy = bound[1] - camera_position.y;
                let dz = bound[2] - camera_position.z;
                dx * dx + dy * dy + dz * dz
            };
            distance(*left)
                .partial_cmp(&distance(*right))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut visible = 0u32;
        for index in visible_indices {
            let start = index * 64;
            let end = start + 64;
            if end <= instance_data.len() {
                let current = &instance_data[start..end];
                if let Some(previous) = previous_instance_data.get(start..end) {
                    cull.push_instance_pair(current, previous);
                } else {
                    cull.push_instance(current);
                }
                visible += 1;
            }
        }
        cull.push_model(offset, visible);
        offset += visible;
    }
    cull.upload(queue);
}

fn gbuffer_texture_descriptor(
    resolution: Vector2<u32>,
    format: TextureFormat,
    label: &'static str,
) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: resolution.x.max(1),
            height: resolution.y.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn add_scene_passes(
    graph: &mut RenderGraph<ScenePass>,
    anti_aliasing: AntiAliasing,
    has_deferred: bool,
    has_forward_opaque: bool,
    has_transparent: bool,
    has_particles: bool,
    has_volumetrics: bool,
    has_bloom: bool,
    has_glare: bool,
    has_reflections: bool,
    has_planar: bool,
    has_clouds: bool,
) {
    graph.add_pass(ScenePass::Shadow, "shadow", &[], &[RES_SHADOW_MAPS]);
    graph.add_pass(
        ScenePass::PrepareWorld,
        "prepare-world",
        &[RES_SHADOW_MAPS],
        &[RES_WORLD],
    );
    if has_planar {
        let mut planar_outputs = vec![RES_PLANAR_REFLECTION];
        if has_glare {
            planar_outputs.push(RES_PLANAR_GLARE);
        }
        graph.add_pass(
            ScenePass::PlanarReflection,
            "planar-reflection",
            &[RES_SHADOW_MAPS, RES_WORLD],
            &planar_outputs,
        );
    }
    graph.add_pass(
        ScenePass::Sky,
        "sky",
        &[RES_ENVIRONMENT, RES_WORLD],
        &[RES_SCENE_COLOR],
    );

    if has_deferred {
        graph.add_pass(
            ScenePass::Gbuffer,
            "gbuffer",
            &[RES_WORLD],
            &[RES_GBUFFER, RES_DEPTH],
        );
        graph.add_pass(
            ScenePass::LightCulling,
            "light-culling",
            &[RES_DEPTH, RES_WORLD],
            &[RES_LIGHT_GRID],
        );
        graph.add_pass(
            ScenePass::DeferredLighting,
            "deferred-lighting",
            &[
                RES_GBUFFER,
                RES_DEPTH,
                RES_SCENE_COLOR,
                RES_WORLD,
                RES_LIGHT_GRID,
            ],
            &[RES_SCENE_COLOR, RES_ENVIRONMENT_SPECULAR],
        );
    } else {
        graph.add_pass(ScenePass::ClearDepth, "clear-depth", &[], &[RES_DEPTH]);
    }

    // Reflections need the deferred G-buffer, so they only run on the deferred
    // path. Forward opaque and transparent geometry draw into scene color first
    // so reflection rays sample them; the composite then writes a separate HDR
    // target that post passes consume, keeping scene color readable while it is
    // sampled and avoiding signed blending into an unsigned HDR format.
    let has_reflections = has_reflections && has_deferred;
    let pre_cloud_color = if has_reflections {
        RES_SCENE_COLOR_COMPOSITE
    } else {
        RES_SCENE_COLOR
    };
    let color_resource = if has_clouds {
        RES_SCENE_COLOR_CLOUDS
    } else {
        pre_cloud_color
    };

    if has_forward_opaque {
        graph.add_pass(
            ScenePass::Models,
            "models",
            &[RES_DEPTH, RES_SHADOW_MAPS, RES_ENVIRONMENT, RES_WORLD],
            &[RES_SCENE_COLOR, RES_DEPTH],
        );
    }

    if has_transparent {
        graph.add_pass(
            ScenePass::Transparent,
            "transparent",
            &[
                RES_SCENE_COLOR,
                RES_DEPTH,
                RES_SHADOW_MAPS,
                RES_ENVIRONMENT,
                RES_WORLD,
            ],
            &[RES_SCENE_COLOR],
        );
    }

    if has_particles {
        graph.add_pass(
            ScenePass::Particles,
            "particles",
            &[
                RES_SCENE_COLOR,
                RES_DEPTH,
                RES_SHADOW_MAPS,
                RES_ENVIRONMENT,
                RES_WORLD,
            ],
            &[RES_SCENE_COLOR],
        );
    }

    if has_reflections {
        graph.add_pass(
            ScenePass::ReflectionProbe,
            "reflection-probe",
            &[RES_SHADOW_MAPS, RES_WORLD],
            &[RES_REFLECTION_PROBE],
        );
    }

    if has_glare {
        // Main-camera glare is also sampled by reflection rays, so it runs
        // before the trace. Planar glare is rendered during each planar layer
        // pass while that plane's depth is current.
        graph.add_pass(ScenePass::Glare, "glare", &[RES_DEPTH], &[RES_GLARE]);
    }

    if has_reflections {
        let mut reflection_inputs = vec![
            RES_SCENE_COLOR,
            RES_DEPTH,
            RES_GBUFFER,
            RES_WORLD,
            RES_ENVIRONMENT_SPECULAR,
            RES_REFLECTION_PROBE,
        ];
        if has_planar {
            reflection_inputs.push(RES_PLANAR_REFLECTION);
        }
        if has_glare {
            reflection_inputs.push(RES_GLARE);
            if has_planar {
                reflection_inputs.push(RES_PLANAR_GLARE);
            }
        }
        graph.add_pass(
            ScenePass::Reflections,
            "reflections",
            &reflection_inputs,
            &[RES_REFLECTION_RAW],
        );
        graph.add_pass(
            ScenePass::ReflectionComposite,
            "reflection-composite",
            &[RES_REFLECTION_RAW, RES_SCENE_COLOR, RES_DEPTH],
            &[RES_SCENE_COLOR_COMPOSITE],
        );
    }

    if has_clouds {
        graph.add_pass(
            ScenePass::Clouds,
            "clouds",
            &[RES_DEPTH, RES_SCENE_COLOR],
            &[RES_CLOUDS],
        );
        graph.add_pass(
            ScenePass::CloudComposite,
            "cloud-composite",
            &[RES_CLOUDS, RES_DEPTH, pre_cloud_color],
            &[RES_SCENE_COLOR_CLOUDS],
        );
    }

    if has_bloom {
        graph.add_pass(ScenePass::Bloom, "bloom", &[color_resource], &[RES_BLOOM]);
    }

    if has_volumetrics {
        graph.add_pass(
            ScenePass::VolumetricInject,
            "volumetric-inject",
            &[RES_WORLD],
            &[RES_VOLUMETRIC],
        );
    }

    // TAA resolves scene color + depth into its history texture, which the
    // tonemap then consumes. The motion pass runs once the opaque depth buffer
    // is complete so its per-object vectors match the visible surfaces.
    if anti_aliasing == AntiAliasing::Taa {
        graph.add_pass(
            ScenePass::TaaMotion,
            "taa-motion",
            &[RES_DEPTH],
            &[RES_TAA_MOTION],
        );
        graph.add_pass(
            ScenePass::Taa,
            "taa",
            &[color_resource, RES_DEPTH, RES_TAA_MOTION],
            &[RES_TAA],
        );
    }

    let tonemap_target = match anti_aliasing {
        AntiAliasing::Off | AntiAliasing::Taa => RES_SURFACE,
        AntiAliasing::Fxaa | AntiAliasing::Smaa => RES_POST_LDR,
    };
    let tonemap_color = match anti_aliasing {
        // TAA resolves into its own history texture before tonemapping.
        AntiAliasing::Taa => RES_TAA,
        AntiAliasing::Off | AntiAliasing::Fxaa | AntiAliasing::Smaa => color_resource,
    };
    let mut tonemap_inputs = vec![tonemap_color, RES_DEPTH];
    if has_volumetrics {
        tonemap_inputs.push(RES_VOLUMETRIC);
    }
    if has_bloom {
        tonemap_inputs.push(RES_BLOOM);
    }
    if has_glare {
        tonemap_inputs.push(RES_GLARE);
    }
    graph.add_pass(
        ScenePass::Tonemap,
        "tonemap",
        &tonemap_inputs,
        &[tonemap_target],
    );
    match anti_aliasing {
        AntiAliasing::Off | AntiAliasing::Taa => {}
        AntiAliasing::Fxaa => {
            graph.add_pass(ScenePass::Fxaa, "fxaa", &[RES_POST_LDR], &[RES_SURFACE]);
        }
        AntiAliasing::Smaa => {
            graph.add_pass(ScenePass::Smaa, "smaa", &[RES_POST_LDR], &[RES_SURFACE]);
        }
    }
}

/// Picks the shadow views the debug passes should sample.
///
/// Returns the selected 2D layer with the `uv_scale` that crops it to its
/// rendered region, and the selected point-light cube face.
fn debug_shadow_sources(
    shadow: Option<&ShadowRenderer>,
    layer: u32,
    face: u32,
) -> (Option<(&TextureView, f32)>, Option<&TextureView>) {
    let Some(shadow) = shadow else {
        return (None, None);
    };

    let layer_index = (layer as usize).min(shadow.layer_views().len().saturating_sub(1));
    let crop = shadow
        .gpu_data()
        .slots
        .iter()
        .take(shadow.gpu_data().active_slot_count() as usize)
        .find(|slot| {
            slot.shadow_type != ignit_shadow::SHADOW_TYPE_POINT
                && slot.layer_index as usize == layer_index
        })
        .map(|slot| slot.uv_scale)
        .unwrap_or(1.0);
    let map = shadow
        .layer_views()
        .get(layer_index)
        .or_else(|| shadow.layer_views().first())
        .map(|view| (view, crop));

    let face_index = (face as usize).min(shadow.cube_face_views().len().saturating_sub(1));
    let cube = shadow
        .cube_face_views()
        .get(face_index)
        .or_else(|| shadow.cube_face_views().first());

    (map, cube)
}

/// Applies this frame's TAA jitter to the realized camera, or to the renderer's
/// fallback camera when the scene has none.
fn apply_camera_jitter(
    scene: &RenderScene,
    fallback: &mut Camera,
    jitter: Vector2<f32>,
    queue: &Queue,
) {
    if let Some(camera) = scene.camera.as_ref() {
        if let Ok(mut camera) = camera.source().write() {
            camera.set_view_projection_jitter(jitter, queue);
        }
    } else {
        fallback.set_view_projection_jitter(jitter, queue);
    }
}

/// Restores the unjittered view-projection after the scene submission.
fn clear_camera_jitter(scene: &RenderScene, fallback: &mut Camera, queue: &Queue) {
    if let Some(camera) = scene.camera.as_ref() {
        if let Ok(mut camera) = camera.source().write() {
            camera.clear_view_projection_jitter(queue);
        }
    } else {
        fallback.clear_view_projection_jitter(queue);
    }
}

/// Reflection matrix for the plane `normal · x + d = 0`.
///
/// A point on the plane is fixed; the normal direction is negated. The matrix
/// is symmetric, which also lets the shader's world-position reconstruction keep
/// working with the mirrored view.
fn reflection_matrix(point: Vector3<f32>, normal: Vector3<f32>) -> Matrix4<f32> {
    let n = normal.normalize();
    let d = -n.dot(point);
    let (xx, yy, zz) = (n.x * n.x, n.y * n.y, n.z * n.z);
    let (xy, xz, yz) = (n.x * n.y, n.x * n.z, n.y * n.z);

    // cgmath fills matrices column by column.
    Matrix4::new(
        1.0 - 2.0 * xx,
        -2.0 * xy,
        -2.0 * xz,
        0.0,
        -2.0 * xy,
        1.0 - 2.0 * yy,
        -2.0 * yz,
        0.0,
        -2.0 * xz,
        -2.0 * yz,
        1.0 - 2.0 * zz,
        0.0,
        -2.0 * n.x * d,
        -2.0 * n.y * d,
        -2.0 * n.z * d,
        1.0,
    )
}

/// Negates clip-space X.
///
/// Mirroring the camera reverses triangle winding. Flipping clip-space X
/// restores it so material cull modes stay valid; the trace shader mirrors the
/// sampled coordinate to compensate.
fn clip_x_flip() -> Matrix4<f32> {
    Matrix4::new(
        -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    )
}

/// CPU time spent recording and submitting the scene.
///
/// The values are updated by [`Renderer::render`] and read by the runtime's
/// frame timing instrumentation.
#[derive(Debug, Clone, Copy, Default)]
pub struct RendererCpuTimings {
    /// Recording the shadow pass.
    pub shadow_ms: f64,
    /// Recording the skybox pass.
    pub skybox_ms: f64,
    /// Recording the model pass.
    pub models_ms: f64,
    /// Recording the volumetric inject/accumulate/composite passes.
    pub volumetrics_ms: f64,
    /// Total command recording before submission.
    pub encode_ms: f64,
    /// `queue.submit` for the scene command buffer and any overlay command
    /// buffers merged into the main submission.
    pub submit_ms: f64,
    /// Timestamp resolve/copy/readback work.
    pub timestamp_readback_ms: f64,
}

/// Records main-encoder overlays and returns command buffers to append to the
/// scene submission.
pub type OverlayCallback<'a> = dyn FnMut(&mut wgpu::CommandEncoder, Option<&wgpu::TextureView>) -> Vec<wgpu::CommandBuffer>
    + 'a;

/// Records compute work into the scene encoder before the scene graph runs.
pub type ComputeCallback<'a> = dyn FnMut(&mut CommandEncoder) + 'a;

/// Empty resources bound when a frame has no shadows.
///
/// The bind-group layout always includes the shadow slots, depth array, cube
/// array and comparison samplers, so they must point at valid GPU objects even
/// when shadow rendering is disabled.
struct ShadowFallbacks {
    slot_data_buffer: wgpu::Buffer,
    depth_view: TextureView,
    depth_sampler: wgpu::Sampler,
    cube_view: TextureView,
    cube_sampler: wgpu::Sampler,
    _depth_texture: wgpu::Texture,
    _cube_texture: wgpu::Texture,
}

impl ShadowFallbacks {
    fn new(device: &Device, queue: &Queue) -> Self {
        let slot_data_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::ShadowFallback::SlotData"),
            size: std::mem::size_of::<ShadowGpuData>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&slot_data_buffer, 0, ShadowGpuData::new().as_bytes());

        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Ignit::ShadowFallback::Depth"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::D2Array),
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });

        let cube_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Ignit::ShadowFallback::CubeDepth"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(TextureViewDimension::CubeArray),
        });
        let cube_view = cube_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(TextureViewDimension::CubeArray),
            ..Default::default()
        });

        let make_comparison_sampler = |label| {
            device.create_sampler(&SamplerDescriptor {
                label: Some(label),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                compare: Some(CompareFunction::LessEqual),
                ..Default::default()
            })
        };

        Self {
            slot_data_buffer,
            depth_view,
            depth_sampler: make_comparison_sampler("Ignit::ShadowFallback::Sampler"),
            cube_view,
            cube_sampler: make_comparison_sampler("Ignit::ShadowFallback::CubeSampler"),
            _depth_texture: depth_texture,
            _cube_texture: cube_texture,
        }
    }
}

/// Resources that keep the world bind group valid before the ECS has produced
/// a camera, light buffer or environment.
struct RendererFallbacks {
    camera: Camera,
    light_buffer: wgpu::Buffer,
    brdf: IblBrdf,
    env_diffuse: Texture,
    env_specular: Texture,
    sky_params: wgpu::Buffer,
    star_map: Texture,
    light_count: wgpu::Buffer,
    shadow: ShadowFallbacks,
    world_bind_group_layout: wgpu::BindGroupLayout,
}

impl RendererFallbacks {
    fn new(device: &Device, queue: &Queue) -> Self {
        let camera = Camera::from_descriptor(CameraDescriptor::default(), device, queue);
        let light_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::Fallback::LightBuffer"),
            size: 64,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let brdf = IblBrdf::generate(device, queue);
        let env_diffuse = Texture::create_empty_cube_texture(
            Some("Ignit::Fallback::IBL Diffuse"),
            Vector2::new(1, 1),
            TextureFormat::R8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
            1,
            device,
        );
        let env_specular = Texture::create_empty_cube_texture(
            Some("Ignit::Fallback::IBL Specular"),
            Vector2::new(1, 1),
            TextureFormat::R8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
            1,
            device,
        );
        let sky_params = WorldEnvironment::make_sky_parameters_buffer(
            &GeneratedSkyParameters::default(),
            device,
        );
        let star_map = ignit_texture::Texture::from_data(
            &[0, 0, 0, 255],
            &ignit_texture::TextureSize {
                width: 1,
                height: 1,
                mip_levels: 1,
                ..Default::default()
            },
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            TextureFormat::Rgba8Unorm,
            wgpu::TextureDimension::D2,
            TextureViewDimension::D2,
            ignit_texture::FilterMode::default(),
            device,
            queue,
        )
        .expect("fallback star map");
        let light_count = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::Fallback::LightCount"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow = ShadowFallbacks::new(device, queue);
        let world_bind_group_layout = ignit_material_shader::make_world_bind_group_layout(device);

        Self {
            camera,
            light_buffer,
            brdf,
            env_diffuse,
            env_specular,
            sky_params,
            star_map,
            light_count,
            shadow,
            world_bind_group_layout,
        }
    }
}

/// Identity of the resources referenced by the world bind group.
///
/// Buffer and texture contents can change every frame without invalidating the
/// binding; only replacing a resource (or reallocating shadow textures) does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WorldBindGroupKey {
    camera: usize,
    light_buffer: usize,
    environment: usize,
    sky_params: usize,
    star_map: usize,
    shadow_generation: Option<u64>,
    cloud_shadow: usize,
}

struct CachedWorldBindGroup {
    key: WorldBindGroupKey,
    bind_group: BindGroup,
    // Keep the identities used by the key alive so allocator address reuse
    // cannot produce a false cache hit.
    _camera_source: Option<Arc<RwLock<Camera>>>,
    _light_buffer: Option<Arc<wgpu::Buffer>>,
    _environment: Option<Arc<WorldEnvironment>>,
}

#[derive(Debug)]
struct TimestampReadback {
    buffer: wgpu::Buffer,
    mapped: Arc<AtomicBool>,
}

/// Pixel rectangle of the surface used by the 3D scene.
///
/// `x`/`y` are relative to the top-left of the surface. Rectangles that cover
/// the whole surface are treated as the fast path by the runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneViewportRect {
    /// Left edge in surface pixels.
    pub x: u32,
    /// Top edge in surface pixels.
    pub y: u32,
    /// Width in surface pixels.
    pub width: u32,
    /// Height in surface pixels.
    pub height: u32,
}

impl SceneViewportRect {
    /// Creates a rectangle from its top-left position and size in surface
    /// pixels.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether the rectangle has zero width or height.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Aspect ratio of the final displayed scene, used by screen-space glare shapes.
fn glare_display_aspect(
    viewport: Option<SceneViewportRect>,
    surface_resolution: Vector2<u32>,
) -> f32 {
    let (width, height) = viewport.filter(|viewport| !viewport.is_empty()).map_or(
        (surface_resolution.x as f32, surface_resolution.y as f32),
        |viewport| (viewport.width as f32, viewport.height as f32),
    );
    width / height.max(1.0)
}

/// Composite state for the pass that writes the final scene to the surface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceComposite {
    viewport: Option<SceneViewportRect>,
    clear: wgpu::Color,
}

impl SurfaceComposite {
    pub(crate) fn full() -> Self {
        Self {
            viewport: None,
            clear: wgpu::Color::BLACK,
        }
    }

    fn new(viewport: Option<SceneViewportRect>, background: [f32; 4]) -> Self {
        Self {
            viewport: viewport.filter(|viewport| !viewport.is_empty()),
            clear: wgpu::Color {
                r: background[0] as f64,
                g: background[1] as f64,
                b: background[2] as f64,
                a: background[3] as f64,
            },
        }
    }

    pub(crate) fn apply(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(viewport) = self.viewport {
            pass.set_viewport(
                viewport.x as f32,
                viewport.y as f32,
                viewport.width as f32,
                viewport.height as f32,
                0.0,
                1.0,
            );
            pass.set_scissor_rect(viewport.x, viewport.y, viewport.width, viewport.height);
        }
    }

    pub(crate) fn clear(&self) -> wgpu::Color {
        self.clear
    }
}

/// Main 3D renderer: owns the HDR targets, deferred/forward pipelines, post
/// chain, shadows, reflections, volumetrics, timestamps, and debug views.
pub struct Renderer {
    surface_texture_format: TextureFormat,
    /// HDR scene-color target format, chosen from the adapter features.
    scene_color_format: TextureFormat,
    /// Native surface size. The internal scene targets can be smaller when
    /// render scaling is active.
    surface_resolution: Vector2<u32>,
    /// Internal 3D scene resolution.
    resolution: Vector2<u32>,
    /// Surface rectangle reserved for the scene, when docked panels shrink it.
    scene_viewport: Option<SceneViewportRect>,
    /// Whether the 3D scene passes should run. When false the target is cleared
    /// to `viewport_background` and only overlays are recorded.
    scene_visible: bool,
    /// Colour used outside the scene viewport.
    viewport_background: [f32; 4],
    render_graph: RenderGraph<ScenePass>,
    texture_pool: TexturePool,
    frame_index: u64,
    anti_aliasing: AntiAliasing,
    smaa_quality: SmaaQuality,
    debug_view: DebugView,
    debug_shadow_layer: u32,
    /// Point-light cube face shown by [`DebugView::PointShadowMap`].
    debug_point_face: u32,
    /// Draw the pipeline overview into the debug stage atlas.
    debug_overview: bool,
    /// Channels blended into colour debug views.
    debug_channels: DebugChannels,
    /// Exposure curve applied to HDR debug views before they reach an LDR
    /// target.
    debug_exposure: f32,
    /// Bloom mip shown by [`DebugView::Bloom`].
    debug_bloom_mip: u32,
    /// Volumetric froxel slice shown by [`DebugView::Volumetrics`].
    debug_volume_slice: u32,
    /// Bumped whenever the stage atlas is recreated.
    debug_atlas_revision: u64,
    debug_view_renderer: DebugViewRenderer,
    exposure: f32,
    bloom_enabled: bool,
    bloom_threshold: f32,
    bloom_intensity: f32,
    light_glare: bool,
    contrast: f32,
    dither: bool,
    glare_stars: bool,
    glare_star_arms: u32,
    glare_star_inner: f32,
    glare_star_outer: f32,
    glare_star_length: f32,
    tonemap: Tonemap,
    fxaa: Fxaa,
    smaa: Option<SmaaTarget>,
    taa: Option<TaaTarget>,
    deferred_lighting: DeferredLighting,
    light_culling: LightCulling,
    volumetric: VolumetricRenderer,
    clouds: CloudRenderer,
    reflection: ReflectionRenderer,
    particles: ParticleRenderer,
    deferred_enabled: bool,
    reflections_enabled: bool,
    reflection_intensity: f32,
    /// Mirrored camera uniforms used by the planar reflection pass.
    planar_cameras: [Camera; MAX_PLANAR_REFLECTORS],
    /// Camera-centered scene cube map used as the off-screen SSR fallback.
    reflection_probe: Option<ReflectionProbe>,
    /// Cached world bind groups for the six reflection probe face cameras.
    probe_bind_group_cache: [Option<CachedWorldBindGroup>; 6],
    /// Per-face cull buffers for the reflection probe.
    probe_cull: Option<Vec<CullResources>>,
    /// Per-plane cull buffers for the mirrored planar reflection cameras.
    planar_cull: Option<Vec<CullResources>>,
    /// Last captured probe state used to skip redundant captures.
    probe_capture_state: Option<ProbeCaptureState>,
    /// Frame index of the last probe capture.
    probe_last_capture_frame: u64,
    /// Plane points/normals consumed by deferred lighting for the flat IBL
    /// specular direction on each reflector.
    planar_params: wgpu::Buffer,
    /// Per-plane world clip planes for the planar reflection passes.
    planar_clip_planes: [wgpu::Buffer; MAX_PLANAR_REFLECTORS],
    /// Disabled clip plane bound by non-planar world bind groups.
    clip_plane_disabled: wgpu::Buffer,
    /// Placeholder layered view bound to the trace when no planar reflector is
    /// active.
    _planar_fallback_texture: wgpu::Texture,
    planar_fallback_view: TextureView,
    shadow_renderer: Option<ShadowRenderer>,
    fallbacks: RendererFallbacks,
    world_bind_group_cache: Option<CachedWorldBindGroup>,
    planar_world_bind_group_cache: [Option<CachedWorldBindGroup>; MAX_PLANAR_REFLECTORS],
    timestamp_query_set: Option<wgpu::QuerySet>,
    timestamp_resolve_buffer: wgpu::Buffer,
    timestamp_staging_bufs: [TimestampReadback; STAGING_SLOTS],
    timestamp_ring: TimestampReadbackRing,
    timestamp_period_ns: f32,
    gpu_timestamps: GpuTimestampHistory,
    prev_cpu_timings: RendererCpuTimings,
}

impl Renderer {
    /// Color format of the swapchain/surface target.
    pub fn surface_texture_format(&self) -> &TextureFormat {
        &self.surface_texture_format
    }

    /// Format of the HDR scene-color target and the bloom/glare intermediates.
    ///
    /// Material pipelines must render to this format.
    pub fn scene_color_format(&self) -> TextureFormat {
        self.scene_color_format
    }

    /// Most recent GPU timestamp deltas in nanoseconds, one per timestamp
    /// slot.
    pub fn prev_gpu_ns(&self) -> [f64; TS_COUNT as usize] {
        self.gpu_timestamps.ns()
    }

    /// Whether the device and renderer expose GPU timestamp queries.
    pub fn gpu_timestamps_supported(&self) -> bool {
        self.timestamp_query_set.is_some()
    }

    /// Generation of the most recently consumed GPU timestamp result.
    ///
    /// Stays unchanged while readbacks are pending or unavailable, so a
    /// capture can mark stale GPU stages.
    pub fn gpu_timestamp_generation(&self) -> u64 {
        self.gpu_timestamps.generation()
    }

    /// Polls completed timestamp readbacks without blocking.
    fn poll_timestamp_readbacks(&mut self, device: &Device) {
        let _ = device.poll(wgpu::PollType::Poll);

        for index in 0..STAGING_SLOTS {
            let Some(generation) = self.timestamp_ring.pending_generation(index) else {
                continue;
            };
            let readback = &self.timestamp_staging_bufs[index];
            if !readback.mapped.load(Ordering::Relaxed) {
                continue;
            }

            let slice = readback.buffer.slice(..);
            let mut raw = [0.0f64; TS_COUNT as usize];
            if let Ok(data) = slice.get_mapped_range() {
                for (index, value) in raw.iter_mut().enumerate() {
                    let start = index * 8;
                    let bytes: [u8; 8] = data[start..start + 8].try_into().unwrap();
                    *value = u64::from_ne_bytes(bytes) as f64;
                }
            }

            readback.buffer.unmap();
            readback.mapped.store(false, Ordering::Relaxed);
            self.timestamp_ring.release(index);
            self.gpu_timestamps
                .accept(generation, raw, self.timestamp_period_ns);
        }
    }

    /// Reserves a free readback slot and marks it pending for this frame.
    fn acquire_timestamp_slot(&mut self, device: &Device) -> Option<usize> {
        self.timestamp_query_set.as_ref()?;

        self.poll_timestamp_readbacks(device);
        let (slot, _generation) = self.timestamp_ring.acquire()?;
        self.timestamp_staging_bufs[slot]
            .mapped
            .store(false, Ordering::Relaxed);
        Some(slot)
    }

    /// Registers the asynchronous map for a slot after the frame is submitted.
    fn map_timestamp_readback(&mut self, slot: usize) {
        let readback = &mut self.timestamp_staging_bufs[slot];
        let mapped = Arc::clone(&readback.mapped);
        readback
            .buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |_| {
                mapped.store(true, Ordering::Relaxed);
            });
    }

    /// CPU timings recorded during the previous frame.
    pub fn prev_cpu_timings(&self) -> RendererCpuTimings {
        self.prev_cpu_timings
    }

    /// Selects the anti-aliasing mode, discarding stale temporal history.
    pub fn set_anti_aliasing(&mut self, anti_aliasing: AntiAliasing) {
        if self.anti_aliasing != anti_aliasing {
            // Any mode change invalidates accumulated history; the target is
            // recreated lazily when TAA is next selected.
            self.taa = None;
        }
        self.anti_aliasing = anti_aliasing;
        if anti_aliasing != AntiAliasing::Smaa {
            self.smaa = None;
        }
    }

    /// Current anti-aliasing mode.
    pub fn anti_aliasing(&self) -> AntiAliasing {
        self.anti_aliasing
    }

    /// Drops temporal history, for example after a camera cut.
    pub fn reset_temporal_history(&mut self) {
        if let Some(taa) = &mut self.taa {
            taa.reset_history();
        }
    }

    /// Selects the SMAA quality preset, recreating SMAA targets when it
    /// changes.
    pub fn set_smaa_quality(&mut self, quality: SmaaQuality) {
        if self.smaa_quality != quality {
            self.smaa_quality = quality;
            self.smaa = None;
        }
    }

    /// Current SMAA quality preset.
    pub fn smaa_quality(&self) -> SmaaQuality {
        self.smaa_quality
    }

    /// Selects the shadow-map layer shown by [`DebugView::ShadowMap`].
    pub fn set_debug_shadow_layer(&mut self, layer: u32) {
        self.debug_shadow_layer = layer;
    }

    /// Shadow-map layer shown by the debug view.
    pub fn debug_shadow_layer(&self) -> u32 {
        self.debug_shadow_layer
    }

    /// Selects the cube face shown by [`DebugView::PointShadowMap`].
    pub fn set_debug_point_face(&mut self, face: u32) {
        self.debug_point_face = face;
    }

    /// Point-shadow cube face shown by the debug view.
    pub fn debug_point_face(&self) -> u32 {
        self.debug_point_face
    }

    /// Selects the fullscreen debug stage, or [`DebugView::Off`] for the normal
    /// frame.
    pub fn set_debug_view(&mut self, debug_view: DebugView) {
        self.debug_view = debug_view;
    }

    /// Current fullscreen debug stage.
    pub fn debug_view(&self) -> DebugView {
        self.debug_view
    }

    /// Draw the pipeline overview into the debug stage atlas.
    pub fn set_debug_overview(&mut self, enabled: bool) {
        self.debug_overview = enabled;
    }

    /// Whether the pipeline-overview tile atlas is being drawn.
    pub fn debug_overview(&self) -> bool {
        self.debug_overview
    }

    /// Sets which color channels are blended into color debug stages.
    pub fn set_debug_channels(&mut self, channels: DebugChannels) {
        self.debug_channels = channels;
    }

    /// Current debug channel selection.
    pub fn debug_channels(&self) -> DebugChannels {
        self.debug_channels
    }

    /// Aspect ratio the scene is displayed at, used to fit screen-space debug
    /// stages and to letterbox shadow maps.
    fn scene_aspect(&self) -> f32 {
        if let Some(viewport) = self.scene_viewport.filter(|viewport| !viewport.is_empty()) {
            return viewport.width as f32 / viewport.height as f32;
        }
        self.surface_resolution.x.max(1) as f32 / self.surface_resolution.y.max(1) as f32
    }

    /// Sets the exposure curve applied to HDR debug stages.
    pub fn set_debug_exposure(&mut self, exposure: f32) {
        self.debug_exposure = exposure.max(0.0);
    }

    /// Exposure curve applied to HDR debug stages.
    pub fn debug_exposure(&self) -> f32 {
        self.debug_exposure
    }

    /// Selects the bloom mip shown by [`DebugView::Bloom`], clamped to the
    /// available chain.
    pub fn set_debug_bloom_mip(&mut self, mip: u32) {
        self.debug_bloom_mip = mip.min((BLOOM_MIP_LEVELS - 1) as u32);
    }

    /// Selects the volumetric froxel slice shown by [`DebugView::Volumetrics`].
    pub fn set_debug_volume_slice(&mut self, slice: u32) {
        self.debug_volume_slice = slice;
    }

    /// Atlas texture sampled by the debug UI's pipeline overview.
    pub fn debug_atlas_view(&self) -> &TextureView {
        self.debug_view_renderer.atlas_view()
    }

    /// Bumped whenever [`Self::debug_atlas_view`] changes.
    pub fn debug_atlas_revision(&self) -> u64 {
        self.debug_atlas_revision
    }

    /// Exposure multiplier applied before the tonemap curve.
    /// Sets the tone-mapping exposure multiplier.
    pub fn set_exposure(&mut self, exposure: f32) {
        self.exposure = exposure.max(0.0);
    }

    /// Current tone-mapping exposure multiplier.
    pub fn exposure(&self) -> f32 {
        self.exposure
    }

    /// Configure the HDR glare sampled during tonemapping.
    /// Configures HDR bloom: enable flag, brightness threshold, and strength.
    pub fn set_bloom(&mut self, enabled: bool, threshold: f32, intensity: f32) {
        self.bloom_enabled = enabled;
        self.bloom_threshold = threshold.max(0.0);
        self.bloom_intensity = intensity.max(0.0);
    }

    /// Current bloom settings as `(enabled, threshold, intensity)`.
    pub fn bloom(&self) -> (bool, f32, f32) {
        (
            self.bloom_enabled,
            self.bloom_threshold,
            self.bloom_intensity,
        )
    }

    /// Enable or disable screen-space glare around positional lights.
    /// Enables or disables screen-space glare around positional lights.
    pub fn set_light_glare(&mut self, enabled: bool) {
        self.light_glare = enabled;
    }

    /// Whether positional-light glare is enabled.
    pub fn light_glare(&self) -> bool {
        self.light_glare
    }

    /// Set the post-tonemap contrast multiplier.
    /// Sets the post-tonemap contrast multiplier.
    pub fn set_contrast(&mut self, contrast: f32) {
        self.contrast = contrast.max(0.0);
    }

    /// Current post-tonemap contrast multiplier.
    pub fn contrast(&self) -> f32 {
        self.contrast
    }

    /// Enable or disable the sub-LSB output dither in the tonemap.
    /// Enables or disables sub-LSB output dithering in the tonemap.
    pub fn set_dither(&mut self, dither: bool) {
        self.dither = dither;
    }

    /// Whether output dithering is enabled.
    pub fn dither(&self) -> bool {
        self.dither
    }

    /// Configure the diffraction stars inside positional-light glare.
    /// Configures diffraction stars inside positional-light glare: enable flag,
    /// arm count, inner/outer radii, and length.
    pub fn set_glare_stars(
        &mut self,
        enabled: bool,
        arms: u32,
        inner: f32,
        outer: f32,
        length: f32,
    ) {
        self.glare_stars = enabled;
        self.glare_star_arms = arms.clamp(2, 8);
        self.glare_star_inner = inner.max(0.0);
        self.glare_star_outer = outer.max(0.0);
        self.glare_star_length = length.clamp(1.0, 12.0);
    }

    /// Current glare star settings as
    /// `(enabled, arms, inner, outer, length)`.
    pub fn glare_stars(&self) -> (bool, u32, f32, f32, f32) {
        (
            self.glare_stars,
            self.glare_star_arms,
            self.glare_star_inner,
            self.glare_star_outer,
            self.glare_star_length,
        )
    }

    /// Enable or disable the deferred path.
    ///
    /// Deferred rendering is the default for opaque PBR materials. Disabling
    /// it routes every opaque material through the forward path, which is
    /// useful for debugging and for scenes where a forward pass is a better
    /// fit.
    pub fn set_deferred_enabled(&mut self, enabled: bool) {
        self.deferred_enabled = enabled;
    }

    /// Whether deferred rendering is enabled for opaque PBR materials.
    pub fn deferred_enabled(&self) -> bool {
        self.deferred_enabled
    }

    /// Enable screen-space reflections for deferred opaque surfaces.
    ///
    /// Reflections need the deferred G-buffer, so forward-only frames ignore
    /// the toggle. `intensity` scales the reflection contribution; `1.0`
    /// replaces the environment reflection completely where a ray hits.
    pub fn set_reflections(&mut self, enabled: bool, intensity: f32) {
        self.reflections_enabled = enabled;
        self.reflection_intensity = intensity.max(0.0);
        if !enabled {
            self.reflection.clear_cache();
            self.planar_world_bind_group_cache = std::array::from_fn(|_| None);
            self.reflection_probe = None;
            self.probe_bind_group_cache = std::array::from_fn(|_| None);
            self.probe_cull = None;
            self.planar_cull = None;
            self.probe_capture_state = None;
            self.probe_last_capture_frame = 0;
        }
    }

    /// Current screen-space reflection settings as `(enabled, intensity)`.
    pub fn reflections(&self) -> (bool, f32) {
        (self.reflections_enabled, self.reflection_intensity)
    }

    /// Human-readable frame-graph dump for debug overlays and logs.
    pub fn render_graph_debug_dump(&self) -> String {
        self.render_graph.debug_dump()
    }

    /// Graphviz representation of the frame graph.
    pub fn render_graph_dot(&self) -> String {
        self.render_graph.to_dot()
    }
}

// 0=shadow start, 1=after shadow, 2=after sky, 3=after G-buffer,
// 4=after light culling, 5=after deferred lighting, 6=after reflections,
// 7=after forward models, 8=after the transparent pass, 9=after volumetric
// inject, 10=after volumetric accumulate, 11=after volumetric integrate,
// 12=after volumetric composite (folded into tonemap), 13=after tonemap,
// 14=after AA.
//
// Every index is written once per frame by `TimestampWrites`, even when the
// pass that owns it is skipped.
const TS_BUF_SIZE: u64 = TS_COUNT as u64 * 8;

/// Number of GPU timestamp samples returned by [`Renderer::prev_gpu_ns`].
pub const GPU_TIMESTAMP_COUNT: usize = TS_COUNT as usize;

impl Renderer {
    /// Creates a renderer for the given surface format and resolution, choosing
    /// the preferred scene-color format from the device features.
    pub fn new(
        surface_texture_format: TextureFormat,
        resolution: Vector2<u32>,
        device: &Device,
        queue: &Queue,
    ) -> Self {
        Self::new_with_scene_color_format(
            surface_texture_format,
            resolution,
            device,
            queue,
            preferred_scene_color_format(device.features()),
        )
    }

    /// Creates a renderer with an explicit scene-color format.
    ///
    /// Reflections subtract the stored `Rgba16Float` specular term from the
    /// scene color, so a 6-bit `Rg11b10Ufloat` base leaves a visible residual
    /// around bright IBL lights (the moon and stars). Callers that enable
    /// reflections should pass [`SCENE_COLOR_FORMAT`].
    pub fn new_with_scene_color_format(
        surface_texture_format: TextureFormat,
        resolution: Vector2<u32>,
        device: &Device,
        queue: &Queue,
        scene_color_format: TextureFormat,
    ) -> Self {
        let has_timestamps = device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

        let timestamp_query_set = if has_timestamps {
            Some(device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("Ignit::TimestampQueries"),
                ty: wgpu::QueryType::Timestamp,
                count: TS_COUNT,
            }))
        } else {
            None
        };

        // Timestamp readback: resolve buffer (QUERY_RESOLVE | COPY_SRC) + double-buffered staging (COPY_DST | MAP_READ).
        // wgpu requires MAP_READ buffers to have ONLY MAP_READ | COPY_DST — no other flags.
        let timestamp_resolve_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::TS_Resolve"),
            size: TS_BUF_SIZE,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let make_staging = |label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: TS_BUF_SIZE,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        };
        let timestamp_staging_bufs = std::array::from_fn(|index| TimestampReadback {
            buffer: make_staging(&format!("Ignit::TS_Staging{index}")),
            mapped: Arc::new(AtomicBool::new(false)),
        });

        let fallbacks = RendererFallbacks::new(device, queue);
        let deferred_lighting = DeferredLighting::new(
            device,
            scene_color_format,
            &fallbacks.world_bind_group_layout,
        );
        let light_culling = LightCulling::new(
            device,
            queue,
            resolution,
            &fallbacks.world_bind_group_layout,
        );
        let volumetric = VolumetricRenderer::new(device, queue, &fallbacks.world_bind_group_layout);
        let clouds = CloudRenderer::new(device, queue, scene_color_format);
        let reflection = ReflectionRenderer::new(
            device,
            scene_color_format,
            &fallbacks.world_bind_group_layout,
        );
        let particles = ParticleRenderer::new(
            device,
            scene_color_format,
            &fallbacks.world_bind_group_layout,
        );
        // The planar passes mirror the active camera across each reflector
        // plane every frame; the initial descriptors only allocate uniforms.
        let planar_cameras: [Camera; MAX_PLANAR_REFLECTORS] = std::array::from_fn(|_| {
            Camera::from_descriptor(CameraDescriptor::default(), device, queue)
        });
        // Plane points/normals used by deferred lighting so the IBL specular
        // direction matches the flat planar reflection for pixels on any
        // reflector. The initial state has reflections disabled.
        let planar_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::PlanarParams"),
            size: PLANAR_PARAMS_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let disabled_clip_plane = [0.0f32, 0.0, 0.0, 1.0];
        let clip_plane_bytes = || {
            let mut bytes = [0u8; 16];
            for (index, value) in disabled_clip_plane.iter().enumerate() {
                bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            bytes
        };
        let clip_plane_disabled = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Ignit::ClipPlaneDisabled"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&clip_plane_disabled, 0, &clip_plane_bytes());
        let planar_clip_planes = std::array::from_fn(|index| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Ignit::PlanarClipPlane"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, &clip_plane_bytes());
            let _ = index;
            buffer
        });
        let planar_fallback_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Ignit::PlanarFallback"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let planar_fallback_view =
            planar_fallback_texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("Ignit::PlanarFallbackView"),
                dimension: Some(TextureViewDimension::D2Array),
                array_layer_count: Some(1),
                ..Default::default()
            });

        Self {
            surface_texture_format,
            scene_color_format,
            surface_resolution: resolution,
            resolution,
            scene_viewport: None,
            scene_visible: true,
            viewport_background: [0.0, 0.0, 0.0, 1.0],
            render_graph: RenderGraph::default(),
            texture_pool: TexturePool::new(3),
            frame_index: 0,
            anti_aliasing: AntiAliasing::default(),
            smaa_quality: SmaaQuality::default(),
            debug_view: DebugView::Off,
            debug_shadow_layer: 0,
            debug_point_face: 0,
            debug_overview: false,
            debug_channels: DebugChannels::RGB,
            debug_exposure: 1.0,
            debug_bloom_mip: 0,
            debug_volume_slice: 0,
            debug_atlas_revision: 1,
            debug_view_renderer: DebugViewRenderer::new(device, surface_texture_format),
            exposure: 1.0,
            bloom_enabled: false,
            bloom_threshold: 4.0,
            bloom_intensity: 0.65,
            light_glare: false,
            contrast: 1.0,
            dither: true,
            glare_stars: true,
            glare_star_arms: 8,
            glare_star_inner: 0.05,
            glare_star_outer: 0.0,
            glare_star_length: 10.0,
            tonemap: Tonemap::new(device, surface_texture_format, SCENE_COLOR_FORMAT),
            fxaa: Fxaa::new(device, queue, surface_texture_format, resolution),
            smaa: None,
            taa: None,
            deferred_lighting,
            light_culling,
            volumetric,
            clouds,
            reflection,
            particles,
            deferred_enabled: true,
            reflections_enabled: false,
            reflection_intensity: 1.0,
            planar_cameras,
            reflection_probe: None,
            probe_bind_group_cache: std::array::from_fn(|_| None),
            probe_cull: None,
            planar_cull: None,
            probe_capture_state: None,
            probe_last_capture_frame: 0,
            planar_params,
            planar_clip_planes,
            clip_plane_disabled,
            _planar_fallback_texture: planar_fallback_texture,
            planar_fallback_view,
            shadow_renderer: None,
            fallbacks,
            world_bind_group_cache: None,
            planar_world_bind_group_cache: std::array::from_fn(|_| None),
            timestamp_query_set,
            timestamp_resolve_buffer,
            timestamp_staging_bufs,
            timestamp_ring: TimestampReadbackRing::new(),
            timestamp_period_ns: {
                let period = queue.get_timestamp_period();
                if period.is_finite() && period > 0.0 {
                    period
                } else {
                    1.0
                }
            },
            gpu_timestamps: GpuTimestampHistory::new(),
            prev_cpu_timings: RendererCpuTimings::default(),
        }
    }

    /// Initializes the shadow renderer with a maximum light-slot count and
    /// shadow-map resolution.
    pub fn enable_shadows(
        &mut self,
        device: &Device,
        queue: &Queue,
        max_slots: u32,
        resolution: u32,
    ) {
        self.shadow_renderer = Some(ShadowRenderer::new(device, queue, max_slots, resolution));
        self.world_bind_group_cache = None;
        self.planar_world_bind_group_cache = std::array::from_fn(|_| None);
        self.probe_bind_group_cache = std::array::from_fn(|_| None);
    }

    /// Borrows the shadow renderer, if shadows were enabled.
    pub fn shadow_renderer(&self) -> Option<&ShadowRenderer> {
        self.shadow_renderer.as_ref()
    }

    /// Mutably borrows the shadow renderer, if shadows were enabled.
    pub fn shadow_renderer_mut(&mut self) -> Option<&mut ShadowRenderer> {
        self.shadow_renderer.as_mut()
    }

    /// Rebuilds surface-format-dependent pipelines for, for example, a
    /// changed swapchain format.
    pub fn set_surface_texture_format(
        &mut self,
        surface_texture_format: TextureFormat,
        device: &Device,
        queue: &Queue,
    ) {
        self.surface_texture_format = surface_texture_format;
        self.tonemap = Tonemap::new(device, surface_texture_format, SCENE_COLOR_FORMAT);
        self.fxaa = Fxaa::new(device, queue, surface_texture_format, self.resolution);
        self.debug_view_renderer = DebugViewRenderer::new(device, surface_texture_format);
        self.debug_atlas_revision = self.debug_atlas_revision.wrapping_add(1);
        self.smaa = None;
        self.taa = None;
    }

    /// Resizes the internal 3D scene targets and dependent effect resources.
    pub fn change_resolution(&mut self, resolution: Vector2<u32>, device: &Device, queue: &Queue) {
        self.resolution = resolution;
        self.fxaa.set_resolution(queue, resolution);
        if let Some(smaa) = &mut self.smaa {
            smaa.resize(device, resolution.x.max(1), resolution.y.max(1));
        }
        if let Some(taa) = &mut self.taa {
            taa.resize(device, resolution.x.max(1), resolution.y.max(1));
        }
        self.clouds.reset_history();
        self.light_culling.ensure(device, queue, resolution);
    }

    /// Updates the native surface size without changing the internal render
    /// resolution.
    ///
    /// The runtime calls this on resize and on resume, then calls
    /// [`Self::change_resolution`] with the scaled internal size.
    pub fn set_surface_resolution(&mut self, resolution: Vector2<u32>) {
        self.surface_resolution = Vector2::new(resolution.x.max(1), resolution.y.max(1));
    }

    /// Internal 3D scene resolution.
    pub fn render_resolution(&self) -> Vector2<u32> {
        self.resolution
    }

    /// Native surface resolution.
    pub fn surface_resolution(&self) -> Vector2<u32> {
        self.surface_resolution
    }

    /// Reserves a sub-rectangle of the surface for the 3D scene.
    ///
    /// A `None` viewport, or one that covers the whole surface, uses the fast
    /// full-surface path. The area outside an inset viewport is cleared to the
    /// configured viewport background before the scene is composited.
    pub fn set_scene_viewport(&mut self, viewport: Option<SceneViewportRect>) {
        self.scene_viewport = viewport;
    }

    /// Returns the inset scene viewport, or `None` for the full surface.
    pub fn scene_viewport(&self) -> Option<SceneViewportRect> {
        self.scene_viewport
    }

    /// Enables or disables the 3D scene passes for the next frame.
    ///
    /// A hidden scene still clears the target to [`Self::viewport_background`]
    /// and records overlay callbacks, so UI and debug overlays keep working.
    pub fn set_scene_visible(&mut self, visible: bool) {
        self.scene_visible = visible;
    }

    /// Whether the 3D scene passes are enabled for the next frame.
    pub fn scene_visible(&self) -> bool {
        self.scene_visible
    }

    /// Linear RGBA background used outside an inset scene viewport.
    pub fn set_viewport_background(&mut self, background: [f32; 4]) {
        self.viewport_background = background;
    }

    /// Linear RGBA background used outside an inset scene viewport.
    pub fn viewport_background(&self) -> [f32; 4] {
        self.viewport_background
    }

    fn has_inset_viewport(&self) -> bool {
        self.scene_viewport.is_some_and(|viewport| {
            !viewport.is_empty()
                && !(viewport.x == 0
                    && viewport.y == 0
                    && viewport.width == self.surface_resolution.x
                    && viewport.height == self.surface_resolution.y)
        })
    }

    fn surface_composite(&self) -> SurfaceComposite {
        if self.has_inset_viewport() {
            SurfaceComposite::new(self.scene_viewport, self.viewport_background)
        } else {
            SurfaceComposite::full()
        }
    }

    /// Returns the camera uniform buffer for this frame.
    ///
    /// Falls back to the renderer's default camera when no ECS camera has been
    /// realized yet, so overlays and the scene always have a valid binding.
    pub fn camera_buffer<'a>(&'a self, scene: &'a RenderScene) -> &'a wgpu::Buffer {
        scene
            .camera
            .as_ref()
            .map(|camera| camera.buffer())
            .unwrap_or_else(|| self.fallbacks.camera.camera_buffer())
    }

    /// Uploads the reflector planes so deferred lighting can use each flat
    /// plane normal for the IBL specular direction. Without this, the
    /// octahedral G-buffer normal quantizes `(0, 1, 0)` to a slightly tilted
    /// normal and the environment moon/star is shifted a few pixels away from
    /// the planar reflection.
    fn write_planar_params(&self, planars: &[PlanarReflection], queue: &Queue) {
        let data = planar_params_bytes(
            planars,
            crate::reflection::ROUGHNESS_FADE_START,
            crate::reflection::ROUGHNESS_FADE_END,
            self.reflection_intensity,
        );
        queue.write_buffer(&self.planar_params, 0, &data);
        let mut disabled = [0u8; 16];
        for (index, value) in [0.0f32, 0.0, 0.0, 1.0].iter().enumerate() {
            disabled[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (index, buffer) in self.planar_clip_planes.iter().enumerate() {
            let Some(planar) = planars.get(index) else {
                queue.write_buffer(buffer, 0, &disabled);
                continue;
            };
            let plane = [
                planar.plane_normal.x,
                planar.plane_normal.y,
                planar.plane_normal.z,
                -planar.plane_normal.dot(planar.plane_point),
            ];
            let mut bytes = [0u8; 16];
            for (slot, value) in plane.iter().enumerate() {
                bytes[slot * 4..slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            queue.write_buffer(buffer, 0, &bytes);
        }
    }

    fn world_bind_group_key(
        &self,
        scene: &RenderScene,
        camera: usize,
        cloud_shadow: usize,
    ) -> WorldBindGroupKey {
        let light_buffer = scene
            .light_buffer
            .as_ref()
            .map(|buffer| Arc::as_ptr(buffer) as usize)
            .unwrap_or_else(|| &self.fallbacks.light_buffer as *const wgpu::Buffer as usize);
        let environment = scene
            .environment
            .as_ref()
            .map(|environment| Arc::as_ptr(environment) as usize)
            .unwrap_or(0);
        let sky_params = scene
            .environment
            .as_ref()
            .and_then(|environment| environment.sky_parameters_buffer())
            .map(|buffer| buffer as *const wgpu::Buffer as usize)
            .unwrap_or_else(|| &self.fallbacks.sky_params as *const wgpu::Buffer as usize);
        let star_map = scene
            .environment
            .as_ref()
            .and_then(|environment| environment.star_map())
            .map(|map| map as *const ignit_texture::Texture as usize)
            .unwrap_or(0);
        let shadow_generation = self
            .shadow_renderer
            .as_ref()
            .map(|shadow_renderer| shadow_renderer.generation());

        WorldBindGroupKey {
            camera,
            light_buffer,
            environment,
            sky_params,
            star_map,
            shadow_generation,
            cloud_shadow,
        }
    }

    fn world_bind_group(
        &mut self,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
    ) -> BindGroup {
        self.write_light_count(scene, queue);

        let camera = scene
            .camera
            .as_ref()
            .map(|camera| camera.source_id())
            .unwrap_or_else(|| {
                self.fallbacks.camera.camera_buffer() as *const wgpu::Buffer as usize
            });
        let cloud_shadow_active = scene.clouds.is_some();
        let cloud_shadow_key = if cloud_shadow_active {
            self.clouds.shadow_generation() as usize + 1
        } else {
            0
        };
        let key = self.world_bind_group_key(scene, camera, cloud_shadow_key);
        if let Some(cached) = &self.world_bind_group_cache
            && cached.key == key
        {
            return cached.bind_group.clone();
        }

        let cloud_shadow_buffer = if cloud_shadow_active {
            self.clouds.shadow_buffer()
        } else {
            self.clouds.fallback_shadow_buffer()
        };
        let bind_group = self.create_world_bind_group(
            scene,
            self.camera_buffer(scene),
            &self.clip_plane_disabled,
            cloud_shadow_buffer,
            device,
        );
        self.world_bind_group_cache = Some(CachedWorldBindGroup {
            key,
            bind_group: bind_group.clone(),
            _camera_source: scene.camera.as_ref().map(|camera| camera.source()),
            _light_buffer: scene.light_buffer.clone(),
            _environment: scene.environment.clone(),
        });
        bind_group
    }

    /// The world bind group for one mirrored planar camera.
    ///
    /// Runs after `PrepareWorld`, so the light count is already current. The
    /// mirror camera buffer is owned by the renderer, so the cached group stays
    /// valid until the light environment or shadow textures change.
    fn planar_world_bind_group(
        &mut self,
        scene: &RenderScene,
        plane: usize,
        device: &Device,
    ) -> BindGroup {
        let camera = self.planar_cameras[plane].camera_buffer() as *const wgpu::Buffer as usize;
        let key = self.world_bind_group_key(scene, camera, 0);
        if let Some(cached) = &self.planar_world_bind_group_cache[plane]
            && cached.key == key
        {
            return cached.bind_group.clone();
        }

        let bind_group = self.create_world_bind_group(
            scene,
            self.planar_cameras[plane].camera_buffer(),
            &self.planar_clip_planes[plane],
            self.clouds.fallback_shadow_buffer(),
            device,
        );
        self.planar_world_bind_group_cache[plane] = Some(CachedWorldBindGroup {
            key,
            bind_group: bind_group.clone(),
            _camera_source: None,
            _light_buffer: scene.light_buffer.clone(),
            _environment: scene.environment.clone(),
        });
        bind_group
    }

    /// Cached world bind group for one reflection-probe cube face camera.
    fn probe_world_bind_group(
        &mut self,
        scene: &RenderScene,
        face: usize,
        probe: &ReflectionProbe,
        device: &Device,
    ) -> BindGroup {
        let camera = probe.camera_buffer(face) as *const wgpu::Buffer as usize;
        let key = self.world_bind_group_key(scene, camera, 0);
        if let Some(cached) = &self.probe_bind_group_cache[face]
            && cached.key == key
        {
            return cached.bind_group.clone();
        }

        let bind_group = self.create_world_bind_group(
            scene,
            probe.camera_buffer(face),
            &self.clip_plane_disabled,
            self.clouds.fallback_shadow_buffer(),
            device,
        );
        self.probe_bind_group_cache[face] = Some(CachedWorldBindGroup {
            key,
            bind_group: bind_group.clone(),
            _camera_source: None,
            _light_buffer: scene.light_buffer.clone(),
            _environment: scene.environment.clone(),
        });
        bind_group
    }

    /// Whether the reflection probe needs a new capture this frame.
    fn probe_capture_due(
        &mut self,
        scene: &RenderScene,
        position: Point3<f32>,
        near: f32,
        far: f32,
    ) -> bool {
        let state = ProbeCaptureState {
            position_bits: [
                position.x.to_bits(),
                position.y.to_bits(),
                position.z.to_bits(),
            ],
            near_bits: near.to_bits(),
            far_bits: far.to_bits(),
            scene_hash: probe_scene_hash(scene),
        };
        let camera_changed = self.probe_capture_state.is_none_or(|previous| {
            previous.position_bits != state.position_bits
                || previous.near_bits != state.near_bits
                || previous.far_bits != state.far_bits
        });
        let scene_changed = self
            .probe_capture_state
            .is_none_or(|previous| previous.scene_hash != state.scene_hash);
        let age = self
            .frame_index
            .saturating_sub(self.probe_last_capture_frame);
        let interval = if scene_changed {
            PROBE_DYNAMIC_REFRESH_INTERVAL
        } else {
            PROBE_IDLE_REFRESH_INTERVAL
        };
        if !camera_changed && age < interval {
            return false;
        }
        self.probe_capture_state = Some(state);
        self.probe_last_capture_frame = self.frame_index;
        true
    }

    /// Captures the scene into the six reflection-probe cube faces.
    fn record_reflection_probe(
        &mut self,
        device: &Device,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        scene: &RenderScene,
    ) {
        let (position, near, far) = scene
            .camera
            .as_ref()
            .map(|camera| (camera.position, camera.near, camera.far))
            .unwrap_or_else(|| {
                (
                    self.fallbacks.camera.position(),
                    self.fallbacks.camera.near(),
                    self.fallbacks.camera.far(),
                )
            });
        if !self.probe_capture_due(scene, position, near, far) {
            return;
        }
        let Some(mut probe) = self.reflection_probe.take() else {
            return;
        };
        probe.update_cameras(position, near, far, queue);
        let sky_shader = scene
            .environment
            .as_deref()
            .map(|environment| environment.material_shader());
        let models = &scene.models;
        let model_count = models.len() as u32;
        let total_instances: u32 = models.iter().map(|model| model.instance_count()).sum();
        let required_instances = total_instances.max(1).next_power_of_two();
        let needs_cull_buffers = self.probe_cull.as_ref().is_none_or(|culls| {
            culls.len() != 6
                || culls[0].capacity() < required_instances
                || culls[0].model_capacity() < model_count.max(1)
        });
        if needs_cull_buffers {
            self.probe_cull = Some(
                (0..6)
                    .map(|_| CullResources::new(device, required_instances, model_count.max(1)))
                    .collect(),
            );
        }
        let bind_groups: Vec<BindGroup> = (0..6)
            .map(|face| self.probe_world_bind_group(scene, face, &probe, device))
            .collect();
        if let Some(culls) = self.probe_cull.as_mut() {
            for (face, cull) in culls.iter_mut().enumerate() {
                let frustum = probe.frustum(face);
                cull_probe_face(cull, models, &frustum, position, queue);
            }
        }
        for face in 0..6 {
            let bind_group = &bind_groups[face];
            let cull = self.probe_cull.as_ref().map(|culls| &culls[face]);
            let face_view = probe.face_view(face);
            self.render_sky_box(face_view, sky_shader, Some(bind_group), encoder);
            self.clear_depth(encoder, probe.depth_view());
            self.render_models(
                models,
                face_view,
                bind_group,
                encoder,
                cull,
                probe.depth_view(),
                ModelDraw::ForwardOpaqueAll,
                Some(position),
            );
            self.render_models(
                models,
                face_view,
                bind_group,
                encoder,
                cull,
                probe.depth_view(),
                ModelDraw::Transparent,
                Some(position),
            );
        }
        probe.generate_mips(encoder);
        self.reflection_probe = Some(probe);
    }

    fn write_light_count(&self, scene: &RenderScene, queue: &Queue) {
        // The light count changes independently of the light buffer identity.
        let mut data = [0u8; 16];
        data[..4].copy_from_slice(&scene.light_count.to_le_bytes());
        queue.write_buffer(&self.fallbacks.light_count, 0, &data);
    }

    fn create_world_bind_group(
        &self,
        scene: &RenderScene,
        camera_buffer: &wgpu::Buffer,
        clip_plane_buffer: &wgpu::Buffer,
        cloud_shadow_buffer: &wgpu::Buffer,
        device: &Device,
    ) -> BindGroup {
        let light_buffer = scene
            .light_buffer
            .as_deref()
            .unwrap_or(&self.fallbacks.light_buffer);

        let (
            diffuse_env_view,
            diffuse_env_sampler,
            specular_env_view,
            specular_env_sampler,
            sky_params,
        ) = match &scene.environment {
            Some(environment) => (
                environment.ibl_diffuse().view(),
                environment.ibl_diffuse().sampler(),
                environment.ibl_specular().view(),
                environment.ibl_specular().sampler(),
                environment
                    .sky_parameters_buffer()
                    .unwrap_or(&self.fallbacks.sky_params),
            ),
            None => (
                self.fallbacks.env_diffuse.view(),
                self.fallbacks.env_diffuse.sampler(),
                self.fallbacks.env_specular.view(),
                self.fallbacks.env_specular.sampler(),
                &self.fallbacks.sky_params,
            ),
        };

        let (star_map_view, star_map_sampler) = match scene
            .environment
            .as_ref()
            .and_then(|environment| environment.star_map())
        {
            Some(map) => (map.view(), map.sampler()),
            None => (
                self.fallbacks.star_map.view(),
                self.fallbacks.star_map.sampler(),
            ),
        };

        let brdf_texture = self.fallbacks.brdf.texture_ref();

        let (
            shadow_slot_buffer,
            shadow_depth_view,
            shadow_sampler,
            cube_shadow_view,
            cube_shadow_sampler,
        ) = match &self.shadow_renderer {
            Some(shadow_renderer) => (
                shadow_renderer.slot_data_buffer(),
                shadow_renderer.depth_texture().view(),
                shadow_renderer.sampler(),
                shadow_renderer.cube_depth_texture().view(),
                shadow_renderer.cube_sampler(),
            ),
            None => (
                &self.fallbacks.shadow.slot_data_buffer,
                &self.fallbacks.shadow.depth_view,
                &self.fallbacks.shadow.depth_sampler,
                &self.fallbacks.shadow.cube_view,
                &self.fallbacks.shadow.cube_sampler,
            ),
        };

        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("World Bind Group"),
            layout: &self.fallbacks.world_bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(
                        camera_buffer.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(
                        light_buffer.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(diffuse_env_view),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(diffuse_env_sampler),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(specular_env_view),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(specular_env_sampler),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(brdf_texture.view()),
                },
                BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(brdf_texture.sampler()),
                },
                BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Buffer(
                        shadow_slot_buffer.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(shadow_depth_view),
                },
                BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
                BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(cube_shadow_view),
                },
                BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::Sampler(cube_shadow_sampler),
                },
                BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.fallbacks.light_count,
                        offset: 0,
                        size: None,
                    }),
                },
                BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::Buffer(sky_params.as_entire_buffer_binding()),
                },
                BindGroupEntry {
                    binding: 15,
                    resource: wgpu::BindingResource::TextureView(star_map_view),
                },
                BindGroupEntry {
                    binding: 16,
                    resource: wgpu::BindingResource::Sampler(star_map_sampler),
                },
                BindGroupEntry {
                    binding: 17,
                    resource: wgpu::BindingResource::Buffer(
                        self.planar_params.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 18,
                    resource: wgpu::BindingResource::Buffer(
                        clip_plane_buffer.as_entire_buffer_binding(),
                    ),
                },
                BindGroupEntry {
                    binding: 19,
                    resource: wgpu::BindingResource::Buffer(
                        cloud_shadow_buffer.as_entire_buffer_binding(),
                    ),
                },
            ],
        })
    }

    /// Renders the 3D scene into `target_view` and records overlays.
    ///
    /// Runs the frame graph described in the crate docs, then invokes the
    /// optional overlay callback, merges any returned command buffers into the
    /// scene submission, and submits the frame. `overlay` allows layer
    /// renderers to record into the scene encoder or return owned submissions.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        target_view: &TextureView,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
        cull: Option<&CullResources>,
        dirty_set: &std::collections::HashSet<u32>,
        overlay: Option<&mut OverlayCallback<'_>>,
    ) {
        self.render_internal(
            target_view,
            None,
            scene,
            device,
            queue,
            cull,
            dirty_set,
            overlay,
            None,
        );
    }

    /// Renders the scene into `scene_target` and clears `output_target` for the
    /// overlays when the two differ.
    #[allow(clippy::too_many_arguments)]
    pub fn render_to(
        &mut self,
        scene_target: &TextureView,
        output_target: Option<&TextureView>,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
        cull: Option<&CullResources>,
        dirty_set: &std::collections::HashSet<u32>,
        overlay: Option<&mut OverlayCallback<'_>>,
    ) {
        self.render_internal(
            scene_target,
            output_target,
            scene,
            device,
            queue,
            cull,
            dirty_set,
            overlay,
            None,
        );
    }

    /// Renders the scene and records registered compute workloads before the
    /// shadow pass.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_compute(
        &mut self,
        target_view: &TextureView,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
        cull: Option<&CullResources>,
        dirty_set: &std::collections::HashSet<u32>,
        overlay: Option<&mut OverlayCallback<'_>>,
        compute: Option<&mut ComputeCallback<'_>>,
    ) {
        self.render_internal(
            target_view,
            None,
            scene,
            device,
            queue,
            cull,
            dirty_set,
            overlay,
            compute,
        );
    }

    /// Offscreen variant of [`Self::render_with_compute`].
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_compute_to(
        &mut self,
        scene_target: &TextureView,
        output_target: Option<&TextureView>,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
        cull: Option<&CullResources>,
        dirty_set: &std::collections::HashSet<u32>,
        overlay: Option<&mut OverlayCallback<'_>>,
        compute: Option<&mut ComputeCallback<'_>>,
    ) {
        self.render_internal(
            scene_target,
            output_target,
            scene,
            device,
            queue,
            cull,
            dirty_set,
            overlay,
            compute,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_internal(
        &mut self,
        target_view: &TextureView,
        output_view: Option<&TextureView>,
        scene: &RenderScene,
        device: &Device,
        queue: &Queue,
        cull: Option<&CullResources>,
        dirty_set: &std::collections::HashSet<u32>,
        overlay: Option<&mut OverlayCallback<'_>>,
        compute: Option<&mut ComputeCallback<'_>>,
    ) {
        let ms = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
        let render_start = Instant::now();

        self.frame_index = self.frame_index.wrapping_add(1);

        if !self.scene_visible {
            let clear = SurfaceComposite::new(None, self.viewport_background).clear();
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Ignit::Render::HiddenScene"),
            });
            if let Some(compute) = compute {
                compute(&mut encoder);
            }
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Ignit::Render::HiddenSceneClear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(clear),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            let overlay_commands = if let Some(overlay) = overlay {
                overlay(&mut encoder, None)
            } else {
                Vec::new()
            };
            self.prev_cpu_timings = RendererCpuTimings::default();
            queue.submit(std::iter::once(encoder.finish()).chain(overlay_commands));
            return;
        }

        self.texture_pool.begin_frame(self.frame_index);
        let volumetric_range = scene
            .volumetrics
            .map_or(1.0, |settings| settings.max_distance.max(0.1));
        self.tonemap.set_params(
            queue,
            &TonemapSettings {
                exposure: self.exposure,
                bloom_threshold: self.bloom_threshold,
                bloom_intensity: if self.bloom_enabled {
                    self.bloom_intensity
                } else {
                    0.0
                },
                contrast: self.contrast,
                glare_stars: self.glare_stars,
                glare_star_arms: self.glare_star_arms,
                glare_star_inner: self.glare_star_inner,
                glare_star_outer: self.glare_star_outer,
                glare_star_length: self.glare_star_length,
                volumetric_range,
                dither: self.dither,
            },
        );
        let (glare_view_projection, glare_camera_position, glare_near, glare_far) = scene
            .camera
            .as_ref()
            .map(|camera| {
                (
                    camera.perspective_view_projection,
                    camera.position,
                    camera.near,
                    camera.far,
                )
            })
            .unwrap_or_else(|| {
                (
                    Matrix4::from_scale(1.0),
                    Point3::new(0.0, 0.0, 0.0),
                    0.1,
                    10_000.0,
                )
            });
        let tonemap_resolution = match self.anti_aliasing {
            // With AA disabled the tonemap pass writes directly to the surface.
            AntiAliasing::Off | AntiAliasing::Taa => self.surface_resolution,
            AntiAliasing::Fxaa | AntiAliasing::Smaa => self.resolution,
        };
        let display_aspect = glare_display_aspect(self.scene_viewport, self.surface_resolution);
        let has_bloom = self.bloom_enabled && self.bloom_intensity > 0.0;
        let has_glare = has_bloom && self.light_glare && !scene.glare_lights.is_empty();
        self.tonemap.set_glare(
            queue,
            glare_view_projection,
            glare_camera_position,
            tonemap_resolution,
            self.resolution,
            display_aspect,
            glare_near,
            glare_far,
            if self.light_glare {
                &scene.glare_lights
            } else {
                &[]
            },
        );

        // SMAA owns the LDR color target. Create it lazily so Fxaa/Off users do
        // not pay for the extra targets.
        if self.anti_aliasing == AntiAliasing::Smaa && self.smaa.is_none() {
            self.smaa = Some(SmaaTarget::new(
                device,
                queue,
                self.resolution.x.max(1),
                self.resolution.y.max(1),
                self.surface_texture_format,
                self.smaa_quality,
            ));
        }
        let smaa = self.smaa.take();
        let smaa_view = smaa.as_ref().map(|smaa| smaa.color_target().clone());

        // TAA reuses the same camera snapshot for reprojection and applies the
        // frame's subpixel jitter to the realized camera buffer. The fallback
        // camera supplies a valid matrix before the ECS has produced one.
        let (taa_view_projection, taa_camera_position) = scene
            .camera
            .as_ref()
            .map(|camera| (camera.perspective_view_projection, camera.position))
            .unwrap_or_else(|| {
                (
                    *self.fallbacks.camera.perspective_view_projection_matrix(),
                    self.fallbacks.camera.position(),
                )
            });
        if self.anti_aliasing == AntiAliasing::Taa && self.taa.is_none() {
            self.taa = Some(TaaTarget::new(
                device,
                self.resolution.x.max(1),
                self.resolution.y.max(1),
                self.scene_color_format,
            ));
        }
        let mut taa = self.taa.take();
        let taa_output_view = taa.as_ref().map(|taa| taa.output().clone());
        if let Some(taa) = taa.as_mut() {
            let jitter = taa.next_jitter(self.resolution);
            apply_camera_jitter(scene, &mut self.fallbacks.camera, jitter, queue);
            taa.prepare(queue, taa_view_projection, taa_camera_position);
        }
        let taa_motion = (self.anti_aliasing == AntiAliasing::Taa).then(|| {
            (
                self.texture_pool.acquire(
                    device,
                    &gbuffer_texture_descriptor(
                        self.resolution,
                        MOTION_UV_FORMAT,
                        "Ignit::TaaMotion",
                    ),
                ),
                self.texture_pool.acquire(
                    device,
                    &gbuffer_texture_descriptor(
                        self.resolution,
                        MOTION_DEPTH_FORMAT,
                        "Ignit::TaaMotionDistance",
                    ),
                ),
            )
        });

        let depth_descriptor = wgpu::TextureDescriptor {
            label: Some("Ignit::Depth"),
            size: wgpu::Extent3d {
                width: self.resolution.x.max(1),
                height: self.resolution.y.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let depth = self.texture_pool.acquire(device, &depth_descriptor);

        let scene_color_descriptor = wgpu::TextureDescriptor {
            label: Some("Ignit::SceneColor"),
            size: wgpu::Extent3d {
                width: self.resolution.x.max(1),
                height: self.resolution.y.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.scene_color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        let scene_color = self.texture_pool.acquire(device, &scene_color_descriptor);

        let post_ldr = (self.anti_aliasing == AntiAliasing::Fxaa).then(|| {
            self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::PostLdr"),
                    size: wgpu::Extent3d {
                        width: self.resolution.x.max(1),
                        height: self.resolution.y.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.surface_texture_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        });

        let mut has_deferred = false;
        let mut has_forward_opaque = false;
        let mut has_transparent = false;
        for model in &scene.models {
            for material in model.materials() {
                match material.render_queue() {
                    RenderQueue::Opaque => {
                        if self.deferred_enabled && material.gbuffer_pipeline().is_some() {
                            has_deferred = true;
                        } else {
                            has_forward_opaque = true;
                        }
                    }
                    RenderQueue::Transparent => has_transparent = true,
                }
            }
        }

        if !has_deferred {
            self.deferred_lighting.clear_cache();
            self.light_culling.clear_cache();
        }

        let shadow_models: Vec<Arc<Model>> = scene
            .models
            .iter()
            .filter(|model| model.casts_shadows())
            .cloned()
            .collect();

        let gbuffer = if has_deferred {
            Some([
                self.texture_pool.acquire(
                    device,
                    &gbuffer_texture_descriptor(
                        self.resolution,
                        GBUFFER_COLOR_FORMATS[0],
                        "Ignit::Gbuffer0",
                    ),
                ),
                self.texture_pool.acquire(
                    device,
                    &gbuffer_texture_descriptor(
                        self.resolution,
                        GBUFFER_COLOR_FORMATS[1],
                        "Ignit::Gbuffer1",
                    ),
                ),
                self.texture_pool.acquire(
                    device,
                    &gbuffer_texture_descriptor(
                        self.resolution,
                        GBUFFER_COLOR_FORMATS[2],
                        "Ignit::Gbuffer2",
                    ),
                ),
            ])
        } else {
            None
        };

        if has_deferred {
            self.light_culling.ensure(device, queue, self.resolution);
        }

        // Screen-space reflections need the deferred G-buffer. They run after
        // deferred lighting and after forward/transparent draws so their rays
        // sample the complete scene color.
        let has_reflections =
            has_deferred && self.reflections_enabled && self.reflection_intensity > 0.0;
        if !has_reflections {
            self.reflection.clear_cache();
        } else if self.reflection_probe.is_none() {
            self.reflection_probe =
                Some(ReflectionProbe::new(device, queue, self.scene_color_format));
            self.probe_bind_group_cache = std::array::from_fn(|_| None);
            self.probe_cull = None;
            self.probe_capture_state = None;
            self.probe_last_capture_frame = 0;
        }

        // Planar reflections additionally need a realized camera to mirror.
        let planars: Vec<PlanarReflection> = if has_reflections && scene.camera.is_some() {
            scene
                .planar_reflections
                .iter()
                .copied()
                .take(MAX_PLANAR_REFLECTORS)
                .collect()
        } else {
            Vec::new()
        };
        let has_planar = !planars.is_empty();
        self.write_planar_params(&planars, queue);
        if !has_planar {
            self.planar_world_bind_group_cache = std::array::from_fn(|_| None);
        }
        let mut planar_camera_positions = Vec::with_capacity(planars.len());
        let mut planar_frustums = Vec::with_capacity(planars.len());
        if let Some(camera) = scene.camera.as_ref() {
            for (index, planar) in planars.iter().enumerate() {
                let mirror = reflection_matrix(planar.plane_point, planar.plane_normal);
                let mirrored_view = camera.view_matrix * mirror;
                // Negating clip-space X restores triangle winding after the
                // mirror flip. The trace shader undoes the horizontal flip when
                // it samples the result.
                let mirrored_projection = clip_x_flip() * camera.projection_matrix;
                let homogeneous = mirror * camera.position.to_homogeneous();
                let mirrored_position = Point3::new(
                    homogeneous.x / homogeneous.w,
                    homogeneous.y / homogeneous.w,
                    homogeneous.z / homogeneous.w,
                );
                planar_frustums.push(Frustum::from_view_projection_matrix(
                    &(camera.projection_matrix * mirrored_view),
                ));
                self.planar_cameras[index].write_view_projection(
                    mirrored_position,
                    mirrored_view,
                    mirrored_projection,
                    2.2,
                    queue,
                );
                planar_camera_positions.push(mirrored_position);
            }
        }
        // Build per-plane cull buffers for the mirrored cameras so planar
        // passes draw only instances inside the reflected view, matching the
        // main camera's CPU frustum culling.
        if has_planar && planar_frustums.len() == planars.len() {
            let models = &scene.models;
            let model_count = models.len() as u32;
            let total_instances: u32 = models.iter().map(|model| model.instance_count()).sum();
            let required_instances = total_instances.max(1).next_power_of_two();
            let needs_cull_buffers = self.planar_cull.as_ref().is_none_or(|culls| {
                culls.len() != planars.len()
                    || culls[0].capacity() < required_instances
                    || culls[0].model_capacity() < model_count.max(1)
            });
            if needs_cull_buffers {
                self.planar_cull = Some(
                    (0..planars.len())
                        .map(|_| CullResources::new(device, required_instances, model_count.max(1)))
                        .collect(),
                );
            }
            if let Some(culls) = self.planar_cull.as_mut() {
                for (index, cull) in culls.iter_mut().enumerate() {
                    cull_probe_face(
                        cull,
                        models,
                        &planar_frustums[index],
                        planar_camera_positions[index],
                        queue,
                    );
                }
            }
        } else {
            self.planar_cull = None;
        }

        let (camera_near, camera_far, camera_is_perspective) = scene
            .camera
            .as_ref()
            .map(|camera| (camera.near, camera.far, camera.projection_is_perspective))
            .unwrap_or_else(|| {
                (
                    self.fallbacks.camera.near(),
                    self.fallbacks.camera.far(),
                    self.fallbacks.camera.is_perspective(),
                )
            });
        let has_planar_glare = has_glare && has_planar;
        if has_planar_glare {
            for (index, planar_camera_position) in planar_camera_positions.iter().enumerate() {
                let planar_view_projection =
                    *self.planar_cameras[index].perspective_view_projection_matrix();
                self.tonemap.set_planar_glare(
                    queue,
                    index,
                    planar_view_projection,
                    *planar_camera_position,
                    self.resolution,
                    self.resolution,
                    display_aspect,
                    camera_near,
                    camera_far,
                    &scene.glare_lights,
                );
            }
        }
        if has_reflections {
            let mut params = ReflectionParams::new(
                [self.resolution.x, self.resolution.y],
                camera_near,
                camera_far,
                camera_is_perspective,
                self.reflection_intensity,
                &planars,
            );
            params.glare_enabled = u32::from(has_glare);
            params.planar_glare_enabled = u32::from(has_planar_glare);
            self.reflection.update_params(queue, params);
        }

        let reflection_raw = has_reflections.then(|| {
            self.texture_pool.acquire(
                device,
                &gbuffer_texture_descriptor(
                    self.resolution,
                    TextureFormat::Rgba16Float,
                    "Ignit::ReflectionRaw",
                ),
            )
        });
        let scene_color_composite = has_reflections.then(|| {
            self.texture_pool.acquire(
                device,
                &gbuffer_texture_descriptor(
                    self.resolution,
                    self.scene_color_format,
                    "Ignit::SceneColorComposite",
                ),
            )
        });
        let deferred_scene_color = has_reflections.then(|| {
            self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::DeferredSceneColor"),
                    size: wgpu::Extent3d {
                        width: self.resolution.x.max(1),
                        height: self.resolution.y.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.scene_color_format,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        });
        // The reflection trace needs the exact environment specular term the
        // lighting pass added. Without reflections the deferred pass uses its
        // colour-only pipeline, so the extra HDR target is not allocated.
        let environment_specular = has_reflections.then(|| {
            self.texture_pool.acquire(
                device,
                &gbuffer_texture_descriptor(
                    self.resolution,
                    TextureFormat::Rgba16Float,
                    "Ignit::EnvironmentSpecular",
                ),
            )
        });
        let planar_target = has_planar.then(|| {
            let plane_count = planars.len().max(1) as u32;
            self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::PlanarReflection"),
                    size: wgpu::Extent3d {
                        width: self.resolution.x.max(1),
                        height: self.resolution.y.max(1),
                        depth_or_array_layers: plane_count,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.scene_color_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        });
        let planar_array_view = planar_target.as_ref().map(|target| {
            target.texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("Ignit::PlanarReflectionArrayView"),
                dimension: Some(TextureViewDimension::D2Array),
                array_layer_count: Some(planars.len().max(1) as u32),
                ..Default::default()
            })
        });
        let planar_layer_views: Vec<TextureView> = planar_target
            .as_ref()
            .map(|target| {
                (0..planars.len())
                    .map(|layer| {
                        target.texture.create_view(&wgpu::TextureViewDescriptor {
                            label: Some("Ignit::PlanarReflectionLayerView"),
                            dimension: Some(TextureViewDimension::D2),
                            base_array_layer: layer as u32,
                            array_layer_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let planar_depth = has_planar.then(|| self.texture_pool.acquire(device, &depth_descriptor));
        // Reflection tracing uses the back faces of closed deferred geometry to
        // measure how thick a visible surface is behind the front depth. This
        // separates a reflected foreground volume from rays that merely pass
        // behind its silhouette.
        let backface_depth = has_reflections.then(|| {
            self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::ReflectionBackfaceDepth"),
                    size: wgpu::Extent3d {
                        width: self.resolution.x.max(1),
                        height: self.resolution.y.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        });
        let pre_cloud_color_view: &TextureView = scene_color_composite
            .as_ref()
            .map(|target| &target.view)
            .unwrap_or(&scene_color.view);
        // The trace always binds a layered planar texture; when planar
        // reflections are off the placeholder is never sampled because the
        // plane count is zero.
        let trace_planar_owned = planar_array_view
            .clone()
            .unwrap_or_else(|| self.planar_fallback_view.clone());
        let trace_planar: &TextureView = &trace_planar_owned;

        let volumetrics = scene.volumetrics.filter(|settings| settings.enabled);
        let has_volumetrics = volumetrics.is_some();
        if !has_volumetrics {
            self.volumetric.reset_history();
        }
        let volumetric_targets = if let Some(settings) = volumetrics {
            self.volumetric.prepare(
                queue,
                &settings,
                self.resolution,
                self.frame_index,
                scene.camera.as_ref().map(|camera| camera.view_matrix),
                scene
                    .camera
                    .as_ref()
                    .map(|camera| camera.perspective_view_projection),
            );
            let grid = self.volumetric.grid();
            let froxel = self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::VolumetricFroxels"),
                    size: wgpu::Extent3d {
                        width: grid[0],
                        height: grid[1],
                        depth_or_array_layers: grid[2],
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: SCENE_COLOR_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            );
            Some(froxel)
        } else {
            None
        };

        let clouds = scene.clouds;
        let has_clouds = clouds.is_some();
        if !has_clouds {
            self.clouds.reset_history();
        }
        if let Some(cloud_config) = clouds.as_ref() {
            self.clouds.prepare(
                device,
                queue,
                cloud_config,
                self.resolution,
                scene
                    .camera
                    .as_ref()
                    .map(|camera| camera.perspective_view_projection),
                scene.camera.as_ref().map(|camera| camera.position),
            );
        }
        let scene_cloud_color = has_clouds.then(|| {
            self.texture_pool.acquire(
                device,
                &gbuffer_texture_descriptor(
                    self.resolution,
                    self.scene_color_format,
                    "Ignit::SceneColorClouds",
                ),
            )
        });
        let color_view: &TextureView = scene_cloud_color
            .as_ref()
            .map(|target| &target.view)
            .unwrap_or(pre_cloud_color_view);

        let bloom_targets = if has_bloom {
            Some(
                (0..BLOOM_MIP_LEVELS)
                    .map(|level| {
                        let divisor = 2u32 << level;
                        let resolution = cgmath::Vector2::new(
                            (tonemap_resolution.x / divisor).max(1),
                            (tonemap_resolution.y / divisor).max(1),
                        );
                        let descriptor = gbuffer_texture_descriptor(
                            resolution,
                            SCENE_COLOR_FORMAT,
                            "Ignit::Bloom",
                        );
                        self.texture_pool.acquire(device, &descriptor)
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };

        let glare_target = if has_glare {
            let resolution = cgmath::Vector2::new(
                (tonemap_resolution.x / 2).max(1),
                (tonemap_resolution.y / 2).max(1),
            );
            let descriptor =
                gbuffer_texture_descriptor(resolution, SCENE_COLOR_FORMAT, "Ignit::Glare");
            Some(self.texture_pool.acquire(device, &descriptor))
        } else {
            None
        };
        let planar_glare_target = if has_planar_glare {
            let resolution = cgmath::Vector2::new(
                (self.resolution.x / 2).max(1),
                (self.resolution.y / 2).max(1),
            );
            Some(self.texture_pool.acquire(
                device,
                &wgpu::TextureDescriptor {
                    label: Some("Ignit::PlanarGlare"),
                    size: wgpu::Extent3d {
                        width: resolution.x,
                        height: resolution.y,
                        depth_or_array_layers: planars.len().max(1) as u32,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SCENE_COLOR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            ))
        } else {
            None
        };
        let planar_glare_array_view = planar_glare_target.as_ref().map(|target| {
            target.texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("Ignit::PlanarGlareArrayView"),
                dimension: Some(TextureViewDimension::D2Array),
                array_layer_count: Some(planars.len().max(1) as u32),
                ..Default::default()
            })
        });
        let planar_glare_layer_views: Vec<TextureView> = planar_glare_target
            .as_ref()
            .map(|target| {
                (0..planars.len())
                    .map(|layer| {
                        target.texture.create_view(&wgpu::TextureViewDescriptor {
                            label: Some("Ignit::PlanarGlareLayerView"),
                            dimension: Some(TextureViewDimension::D2),
                            base_array_layer: layer as u32,
                            array_layer_count: Some(1),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The trace always binds both glare textures; disabled glare flags mean
        // the placeholder views are never sampled.
        let trace_glare: &TextureView = glare_target
            .as_ref()
            .map(|target| &target.view)
            .unwrap_or(&scene_color.view);
        let trace_planar_glare_owned = planar_glare_array_view
            .clone()
            .unwrap_or_else(|| self.planar_fallback_view.clone());
        let trace_planar_glare: &TextureView = &trace_planar_glare_owned;

        let mut volumetric_accumulated: Option<TextureView> = None;
        let mut volumetric_integrated: Option<TextureView> = None;
        let mut graph = std::mem::take(&mut self.render_graph);
        graph.begin_frame();
        if compute.is_some() {
            graph.add_pass(ScenePass::Compute, "compute", &[], &[]);
        }
        let has_particles = scene
            .particles
            .iter()
            .any(|batch| batch.count > 0 && batch.target == ParticleRenderTarget::Scene3D);
        add_scene_passes(
            &mut graph,
            self.anti_aliasing,
            has_deferred,
            has_forward_opaque,
            has_transparent,
            has_particles,
            has_volumetrics,
            has_bloom,
            has_glare,
            has_reflections,
            has_planar,
            has_clouds,
        );
        if self.debug_overview {
            graph.add_pass(ScenePass::DebugOverview, "debug-overview", &[], &[]);
        }
        if self.debug_view != DebugView::Off {
            graph.add_pass(ScenePass::DebugView, "debug-view", &[], &[]);
        }
        graph.compile().expect("render graph must be acyclic");

        let mut command_encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Ignit::Render::Encoder"),
        });

        // Reserve a readback buffer before recording timestamps. If every
        // staging slot is still waiting for its map callback, skip timestamp
        // capture for this frame instead of overwriting a pending buffer.
        let timestamp_slot = self.acquire_timestamp_slot(device);
        // Clone the handle: the pass closure borrows `self` mutably, so it
        // cannot keep a reference into the renderer alive. This is a refcount
        // bump, not a GPU copy.
        let timestamp_query_set = timestamp_slot.and(self.timestamp_query_set.clone());
        let mut timestamps = TimestampWrites::new(timestamp_query_set.as_ref());

        // Write timestamp 0: start of shadow pass.
        timestamps.write_until(&mut command_encoder, 0);

        let mut world_bind_group: Option<BindGroup> = None;
        let camera_position = scene.camera.as_ref().map(|camera| camera.position);
        let mut shadow_ms = 0.0;
        let mut skybox_ms = 0.0;
        let mut models_ms = 0.0;
        let mut volumetrics_ms = 0.0;
        let mut compute_callback = compute;

        graph
            .execute(
                &mut command_encoder,
                device,
                queue,
                |pass, context| match pass {
                    ScenePass::Compute => {
                        if let Some(callback) = compute_callback.as_mut() {
                            callback(context.encoder);
                        }
                    }
                    ScenePass::Shadow => {
                        if let Some(shadow_renderer) = self.shadow_renderer.as_mut()
                            && let Some(camera) = &scene.camera
                        {
                            shadow_renderer.render(
                                context.encoder,
                                &shadow_models,
                                &scene.shadow_lights,
                                &camera.perspective_view_projection,
                                camera.near,
                                camera.far,
                                context.device,
                                context.queue,
                                dirty_set,
                                scene.shadow_pcf_taps,
                            );
                        }
                        timestamps.write_until(context.encoder, 1);
                    }
                    ScenePass::PrepareWorld => {
                        if let Some(environment) = scene.environment.as_deref() {
                            environment.record_pending_dynamic_sky_update(context.encoder);
                        }
                        world_bind_group = Some(self.world_bind_group(scene, device, queue));
                    }
                    ScenePass::PlanarReflection => {
                        if let (Some(_target), Some(planar_depth)) =
                            (planar_target.as_ref(), planar_depth.as_ref())
                        {
                            let bind_groups: Vec<BindGroup> = (0..planar_layer_views.len())
                                .map(|plane| {
                                    self.planar_world_bind_group(scene, plane, context.device)
                                })
                                .collect();
                            let sky_shader = scene
                                .environment
                                .as_deref()
                                .map(|environment| environment.material_shader());
                            // Render the primary plane last so the shared depth
                            // target ends up containing its depth for the
                            // planar glare pass.
                            for plane in (0..planar_layer_views.len()).rev() {
                                let target_view = &planar_layer_views[plane];
                                let planar_bind_group = &bind_groups[plane];
                                let planar_camera_position =
                                    planar_camera_positions.get(plane).copied();
                                self.render_sky_box(
                                    target_view,
                                    sky_shader,
                                    Some(planar_bind_group),
                                    context.encoder,
                                );
                                self.clear_depth(context.encoder, &planar_depth.view);
                                let plane_cull =
                                    self.planar_cull.as_ref().and_then(|culls| culls.get(plane));
                                self.render_models(
                                    &scene.models,
                                    target_view,
                                    planar_bind_group,
                                    context.encoder,
                                    plane_cull,
                                    &planar_depth.view,
                                    ModelDraw::ForwardOpaqueAll,
                                    planar_camera_position,
                                );
                                self.render_models(
                                    &scene.models,
                                    target_view,
                                    planar_bind_group,
                                    context.encoder,
                                    plane_cull,
                                    &planar_depth.view,
                                    ModelDraw::Transparent,
                                    planar_camera_position,
                                );
                                if has_planar_glare
                                    && let Some(glare_view) = planar_glare_layer_views.get(plane)
                                {
                                    self.tonemap.record_planar_glare(
                                        context.device,
                                        context.encoder,
                                        plane,
                                        &planar_depth.view,
                                        glare_view,
                                    );
                                }
                            }
                        }
                    }
                    ScenePass::ReflectionProbe => {
                        self.record_reflection_probe(
                            context.device,
                            context.queue,
                            context.encoder,
                            scene,
                        );
                    }
                    ScenePass::Sky => {
                        self.render_sky_box(
                            &scene_color.view,
                            scene
                                .environment
                                .as_deref()
                                .map(|environment| environment.material_shader()),
                            world_bind_group.as_ref(),
                            context.encoder,
                        );
                        timestamps.write_until(context.encoder, 2);
                    }
                    ScenePass::Gbuffer => {
                        if let (Some(bind_group), Some(gbuffer)) =
                            (world_bind_group.as_ref(), gbuffer.as_ref())
                        {
                            self.render_gbuffer_models(
                                &scene.models,
                                gbuffer,
                                bind_group,
                                context.encoder,
                                cull,
                                &depth.view,
                                camera_position,
                            );
                        }
                        if let (Some(bind_group), Some(backface)) =
                            (world_bind_group.as_ref(), backface_depth.as_ref())
                        {
                            self.render_backface_depth_models(
                                &scene.models,
                                bind_group,
                                context.encoder,
                                cull,
                                camera_position,
                                &backface.view,
                            );
                        }
                        timestamps.write_until(context.encoder, 3);
                    }
                    ScenePass::LightCulling => {
                        if let Some(bind_group) = world_bind_group.as_ref() {
                            self.light_culling.record(
                                context.device,
                                context.encoder,
                                bind_group,
                                &depth.view,
                            );
                        }
                        timestamps.write_until(context.encoder, 4);
                    }
                    ScenePass::DeferredLighting => {
                        if let (Some(bind_group), Some(gbuffer)) =
                            (world_bind_group.as_ref(), gbuffer.as_ref())
                        {
                            let tile_counts = self.light_culling.counts().clone();
                            let tile_indices = self.light_culling.indices().clone();
                            let tile_params = self.light_culling.params().clone();
                            self.deferred_lighting.record(
                                context.device,
                                context.encoder,
                                bind_group,
                                &gbuffer[0].view,
                                &gbuffer[1].view,
                                &gbuffer[2].view,
                                &depth.view,
                                &tile_counts,
                                &tile_indices,
                                &tile_params,
                                &scene_color.view,
                                environment_specular.as_ref().map(|target| &target.view),
                            );
                        }
                        if let Some(snapshot) = deferred_scene_color.as_ref() {
                            context.encoder.copy_texture_to_texture(
                                wgpu::TexelCopyTextureInfo {
                                    texture: &scene_color.texture,
                                    mip_level: 0,
                                    origin: wgpu::Origin3d::ZERO,
                                    aspect: wgpu::TextureAspect::All,
                                },
                                wgpu::TexelCopyTextureInfo {
                                    texture: &snapshot.texture,
                                    mip_level: 0,
                                    origin: wgpu::Origin3d::ZERO,
                                    aspect: wgpu::TextureAspect::All,
                                },
                                wgpu::Extent3d {
                                    width: self.resolution.x.max(1),
                                    height: self.resolution.y.max(1),
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                        timestamps.write_until(context.encoder, 5);
                    }
                    ScenePass::Reflections => {
                        // Close the transparent slot when that pass was skipped.
                        timestamps.write_until(context.encoder, 7);
                        if let (
                            Some(bind_group),
                            Some(gbuffer),
                            Some(raw),
                            Some(environment_specular),
                            Some(backface),
                        ) = (
                            world_bind_group.as_ref(),
                            gbuffer.as_ref(),
                            reflection_raw.as_ref(),
                            environment_specular.as_ref(),
                            backface_depth.as_ref(),
                        ) {
                            let (probe_view, probe_sampler) = {
                                let probe = self
                                    .reflection_probe
                                    .as_ref()
                                    .expect("reflection probe allocated with reflections");
                                (probe.array_view(), probe.sampler())
                            };
                            self.reflection.record_trace(
                                context.device,
                                context.encoder,
                                bind_group,
                                &scene_color.view,
                                &depth.view,
                                [&gbuffer[0].view, &gbuffer[1].view, &gbuffer[2].view],
                                &environment_specular.view,
                                trace_planar,
                                trace_glare,
                                trace_planar_glare,
                                probe_view,
                                probe_sampler,
                                &backface.texture,
                                [self.resolution.x, self.resolution.y],
                                &raw.view,
                            );
                        }
                    }
                    ScenePass::ReflectionComposite => {
                        if let (Some(raw), Some(composite), Some(deferred)) = (
                            reflection_raw.as_ref(),
                            scene_color_composite.as_ref(),
                            deferred_scene_color.as_ref(),
                        ) {
                            self.reflection.record_composite(
                                context.device,
                                context.encoder,
                                &raw.view,
                                &scene_color.view,
                                &deferred.view,
                                &composite.view,
                            );
                        }
                        timestamps.write_until(context.encoder, 8);
                    }
                    ScenePass::ClearDepth => {
                        self.clear_depth(context.encoder, &depth.view);
                    }
                    ScenePass::Models => {
                        // Close skipped deferred slots before forward models.
                        timestamps.write_until(context.encoder, 5);
                        if let Some(bind_group) = world_bind_group.as_ref() {
                            let draw = if has_deferred {
                                ModelDraw::ForwardOpaque
                            } else {
                                ModelDraw::ForwardOpaqueAll
                            };
                            self.render_models(
                                &scene.models,
                                &scene_color.view,
                                bind_group,
                                context.encoder,
                                cull,
                                &depth.view,
                                draw,
                                camera_position,
                            );
                        }
                        timestamps.write_until(context.encoder, 6);
                    }
                    ScenePass::Transparent => {
                        // Close the forward-model section if that pass was
                        // skipped, so transparency is not attributed to it.
                        timestamps.write_until(context.encoder, 6);
                        if let Some(bind_group) = world_bind_group.as_ref() {
                            self.render_models(
                                &scene.models,
                                &scene_color.view,
                                bind_group,
                                context.encoder,
                                cull,
                                &depth.view,
                                ModelDraw::Transparent,
                                camera_position,
                            );
                        }
                        timestamps.write_until(context.encoder, 7);
                    }
                    ScenePass::Particles => {
                        if let Some(bind_group) = world_bind_group.as_ref() {
                            self.particles.render(
                                context.device,
                                context.queue,
                                context.encoder,
                                &scene_color.view,
                                &depth.view,
                                bind_group,
                                &scene.particles,
                            );
                        }
                    }
                    ScenePass::Clouds => {
                        self.clouds
                            .record_clouds(context.device, context.encoder, &depth.view);
                    }
                    ScenePass::CloudComposite => {
                        if let Some(target) = scene_cloud_color.as_ref() {
                            self.clouds.record_composite(
                                context.device,
                                context.encoder,
                                pre_cloud_color_view,
                                &target.view,
                            );
                        }
                    }
                    ScenePass::Bloom => {
                        if let Some(targets) = bloom_targets.as_ref() {
                            let views: Vec<&TextureView> =
                                targets.iter().map(|target| &target.view).collect();
                            self.tonemap.record_bloom(
                                context.device,
                                context.encoder,
                                color_view,
                                &views,
                            );
                        }
                    }
                    ScenePass::Glare => {
                        if let Some(glare) = glare_target.as_ref() {
                            self.tonemap.record_glare(
                                context.device,
                                context.encoder,
                                &depth.view,
                                &glare.view,
                            );
                        }
                    }
                    ScenePass::VolumetricInject => {
                        // Close the transparent section if that pass was skipped.
                        timestamps.write_until(context.encoder, 8);
                        if let (Some(bind_group), Some(targets)) =
                            (world_bind_group.as_ref(), volumetric_targets.as_ref())
                        {
                            self.volumetric.record_inject(
                                context.device,
                                context.encoder,
                                bind_group,
                                &targets.view,
                            );
                            timestamps.write_until(context.encoder, 9);
                            volumetric_accumulated = self.volumetric.record_accumulate(
                                context.device,
                                context.queue,
                                context.encoder,
                                bind_group,
                                &targets.view,
                            );
                            timestamps.write_until(context.encoder, 10);
                            let source = volumetric_accumulated.as_ref().unwrap_or(&targets.view);
                            volumetric_integrated = Some(self.volumetric.record_integrate(
                                context.device,
                                context.queue,
                                context.encoder,
                                source,
                            ));
                            timestamps.write_until(context.encoder, 11);
                            // The composite moved into tonemap; keep the
                            // query slot so stage history stays aligned.
                            timestamps.write_until(context.encoder, 12);
                        } else {
                            // No volumetric targets this frame; close the slots
                            // at the pass boundary.
                            timestamps.write_until(context.encoder, 12);
                        }
                    }
                    ScenePass::Tonemap => {
                        // Close the volumetric slots if that pass was skipped.
                        timestamps.write_until(context.encoder, 12);
                        let tonemap_target = match self.anti_aliasing {
                            AntiAliasing::Off | AntiAliasing::Taa => target_view,
                            AntiAliasing::Fxaa => post_ldr
                                .as_ref()
                                .map(|post_ldr| &post_ldr.view)
                                .unwrap_or(target_view),
                            AntiAliasing::Smaa => smaa_view.as_ref().expect("SMAA target view"),
                        };
                        let tonemap_color = match self.anti_aliasing {
                            AntiAliasing::Taa => taa_output_view.as_ref().unwrap_or(color_view),
                            AntiAliasing::Off | AntiAliasing::Fxaa | AntiAliasing::Smaa => {
                                color_view
                            }
                        };
                        let composite = if matches!(
                            self.anti_aliasing,
                            AntiAliasing::Off | AntiAliasing::Taa
                        ) {
                            self.surface_composite()
                        } else {
                            SurfaceComposite::full()
                        };
                        self.tonemap.record(
                            context.device,
                            context.queue,
                            context.encoder,
                            tonemap_color,
                            &depth.view,
                            tonemap_target,
                            volumetric_integrated.as_ref(),
                            bloom_targets
                                .as_ref()
                                .and_then(|targets| targets.first())
                                .map(|target| &target.view),
                            glare_target.as_ref().map(|glare| &glare.view),
                            composite,
                        );
                        timestamps.write_until(context.encoder, 12);
                        if matches!(self.anti_aliasing, AntiAliasing::Off | AntiAliasing::Taa) {
                            // TAA runs before tonemap, so its cost is folded
                            // into the tonemap stage; close the AA slot here.
                            timestamps.write_until(context.encoder, 14);
                        }
                    }
                    ScenePass::TaaMotion => {
                        if let (Some(taa), Some(motion)) = (taa.as_mut(), taa_motion.as_ref()) {
                            taa.record_motion(
                                context.device,
                                context.encoder,
                                &scene.models,
                                cull,
                                &depth.view,
                                &motion.0.view,
                                &motion.1.view,
                                camera_position,
                            );
                        }
                    }
                    ScenePass::Taa => {
                        if let (Some(taa), Some(motion)) = (taa.as_mut(), taa_motion.as_ref()) {
                            taa.record(
                                context.device,
                                context.encoder,
                                color_view,
                                &depth.view,
                                &motion.0.view,
                                &motion.1.view,
                            );
                        }
                    }
                    ScenePass::Fxaa => {
                        if let Some(post_ldr) = &post_ldr {
                            self.fxaa.record(
                                context.device,
                                context.encoder,
                                &post_ldr.view,
                                target_view,
                                self.surface_composite(),
                            );
                        }
                        timestamps.write_until(context.encoder, 14);
                    }
                    ScenePass::Smaa => {
                        if let Some(smaa) = smaa.as_ref() {
                            smaa.record(context.encoder, target_view, self.surface_composite());
                        }
                        timestamps.write_until(context.encoder, 14);
                    }
                    ScenePass::DebugOverview => {
                        let (shadow_map, point_shadow) = debug_shadow_sources(
                            self.shadow_renderer.as_ref(),
                            self.debug_shadow_layer,
                            self.debug_point_face,
                        );
                        let bloom_mip = (self.debug_bloom_mip as usize).min(
                            bloom_targets
                                .as_ref()
                                .map_or(0, |t| t.len().saturating_sub(1)),
                        );

                        let mut tiles = Vec::with_capacity(DebugView::TILES.len());
                        tiles.push(DebugTile {
                            stage: DebugView::SceneColor,
                            source: DebugTileSource::Color { view: color_view },
                        });
                        tiles.push(DebugTile {
                            stage: DebugView::Depth,
                            source: DebugTileSource::Depth {
                                view: &depth.view,
                                crop: 1.0,
                            },
                        });
                        if let Some(gbuffer) = gbuffer.as_ref() {
                            for (stage, target) in [
                                (DebugView::GbufferAlbedo, &gbuffer[0].view),
                                (DebugView::GbufferNormal, &gbuffer[1].view),
                                (DebugView::GbufferMaterial, &gbuffer[1].view),
                                (DebugView::GbufferEmissive, &gbuffer[2].view),
                            ] {
                                tiles.push(DebugTile {
                                    stage,
                                    source: DebugTileSource::Color { view: target },
                                });
                            }
                        }
                        if has_deferred {
                            tiles.push(DebugTile {
                                stage: DebugView::LightGrid,
                                source: DebugTileSource::Grid {
                                    counts: self.light_culling.counts(),
                                    tiles_x: self.light_culling.tiles_x(),
                                    tiles_y: self.light_culling.tiles_y(),
                                    max_lights: crate::light_culling::MAX_LIGHTS_PER_TILE,
                                },
                            });
                        }
                        if let Some(targets) = bloom_targets.as_ref()
                            && let Some(target) = targets.get(bloom_mip)
                        {
                            tiles.push(DebugTile {
                                stage: DebugView::Bloom,
                                source: DebugTileSource::Color { view: &target.view },
                            });
                        }
                        if let Some(glare) = glare_target.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::Glare,
                                source: DebugTileSource::Color { view: &glare.view },
                            });
                        }
                        if let Some(volume) = volumetric_targets.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::Volumetrics,
                                source: DebugTileSource::Volume { view: &volume.view },
                            });
                        }
                        if let Some(raw) = reflection_raw.as_ref() {
                            for stage in [DebugView::Reflections, DebugView::ReflectionDelta] {
                                tiles.push(DebugTile {
                                    stage,
                                    source: DebugTileSource::Color { view: &raw.view },
                                });
                            }
                        }
                        if let Some(target) = environment_specular.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::EnvironmentSpecular,
                                source: DebugTileSource::Color { view: &target.view },
                            });
                        }
                        if let Some(view) = planar_layer_views.first() {
                            tiles.push(DebugTile {
                                stage: DebugView::PlanarReflection,
                                source: DebugTileSource::Color { view },
                            });
                        }
                        if let Some((view, crop)) = shadow_map {
                            tiles.push(DebugTile {
                                stage: DebugView::ShadowMap,
                                source: DebugTileSource::Depth { view, crop },
                            });
                        }
                        if let Some(view) = point_shadow {
                            tiles.push(DebugTile {
                                stage: DebugView::PointShadowMap,
                                source: DebugTileSource::Depth { view, crop: 1.0 },
                            });
                        }
                        if let Some(view) = taa_output_view.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::TaaColor,
                                source: DebugTileSource::Color { view },
                            });
                        }
                        if let Some(taa) = taa.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::TaaHistory,
                                source: DebugTileSource::Color {
                                    view: taa.history_view(),
                                },
                            });
                        }
                        if let Some(fxaa_input) = post_ldr.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::FxaaInput,
                                source: DebugTileSource::Color {
                                    view: &fxaa_input.view,
                                },
                            });
                        }
                        if let Some(smaa) = smaa.as_ref() {
                            tiles.push(DebugTile {
                                stage: DebugView::SmaaEdges,
                                source: DebugTileSource::Color {
                                    view: smaa.edges_target(),
                                },
                            });
                            tiles.push(DebugTile {
                                stage: DebugView::SmaaBlend,
                                source: DebugTileSource::Color {
                                    view: smaa.blend_target(),
                                },
                            });
                        }

                        self.debug_view_renderer.record_tiles(
                            context.encoder,
                            context.device,
                            context.queue,
                            &tiles,
                            self.debug_exposure,
                            self.debug_channels,
                            self.debug_volume_slice,
                            self.scene_aspect(),
                            [0.015, 0.017, 0.022, 1.0],
                        );
                    }
                    ScenePass::DebugView => {
                        let stage = self.debug_view;
                        let (shadow_map, point_shadow) = debug_shadow_sources(
                            self.shadow_renderer.as_ref(),
                            self.debug_shadow_layer,
                            self.debug_point_face,
                        );
                        let bloom_mip = (self.debug_bloom_mip as usize).min(
                            bloom_targets
                                .as_ref()
                                .map_or(0, |t| t.len().saturating_sub(1)),
                        );

                        let source = match stage {
                            DebugView::Off => None,
                            DebugView::SceneColor => {
                                Some(DebugTileSource::Color { view: color_view })
                            }
                            DebugView::Depth => Some(DebugTileSource::Depth {
                                view: &depth.view,
                                crop: 1.0,
                            }),
                            DebugView::GbufferAlbedo => Some(DebugTileSource::Color {
                                view: gbuffer
                                    .as_ref()
                                    .map(|gbuffer| &gbuffer[0].view)
                                    .unwrap_or(color_view),
                            }),
                            DebugView::GbufferNormal | DebugView::GbufferMaterial => {
                                Some(DebugTileSource::Color {
                                    view: gbuffer
                                        .as_ref()
                                        .map(|gbuffer| &gbuffer[1].view)
                                        .unwrap_or(color_view),
                                })
                            }
                            DebugView::GbufferEmissive => Some(DebugTileSource::Color {
                                view: gbuffer
                                    .as_ref()
                                    .map(|gbuffer| &gbuffer[2].view)
                                    .unwrap_or(color_view),
                            }),
                            DebugView::LightGrid => Some(if has_deferred {
                                DebugTileSource::Grid {
                                    counts: self.light_culling.counts(),
                                    tiles_x: self.light_culling.tiles_x(),
                                    tiles_y: self.light_culling.tiles_y(),
                                    max_lights: crate::light_culling::MAX_LIGHTS_PER_TILE,
                                }
                            } else {
                                DebugTileSource::Color { view: color_view }
                            }),
                            DebugView::Bloom => Some(DebugTileSource::Color {
                                view: bloom_targets
                                    .as_ref()
                                    .and_then(|targets| targets.get(bloom_mip))
                                    .map(|target| &target.view)
                                    .unwrap_or(color_view),
                            }),
                            DebugView::Glare => Some(DebugTileSource::Color {
                                view: glare_target
                                    .as_ref()
                                    .map(|target| &target.view)
                                    .unwrap_or(color_view),
                            }),
                            DebugView::Volumetrics => Some(
                                volumetric_targets
                                    .as_ref()
                                    .map(|target| DebugTileSource::Volume { view: &target.view })
                                    .unwrap_or(DebugTileSource::Color { view: color_view }),
                            ),
                            DebugView::Reflections | DebugView::ReflectionDelta => {
                                Some(DebugTileSource::Color {
                                    view: reflection_raw
                                        .as_ref()
                                        .map(|raw| &raw.view)
                                        .unwrap_or(color_view),
                                })
                            }
                            DebugView::EnvironmentSpecular => Some(DebugTileSource::Color {
                                view: environment_specular
                                    .as_ref()
                                    .map(|target| &target.view)
                                    .unwrap_or(color_view),
                            }),
                            DebugView::PlanarReflection => Some(DebugTileSource::Color {
                                view: planar_layer_views.first().unwrap_or(color_view),
                            }),
                            DebugView::ShadowMap => Some(shadow_map.map_or(
                                DebugTileSource::Depth {
                                    view: &depth.view,
                                    crop: 1.0,
                                },
                                |(view, crop)| DebugTileSource::Depth { view, crop },
                            )),
                            DebugView::PointShadowMap => Some(
                                point_shadow
                                    .map(|view| DebugTileSource::Depth { view, crop: 1.0 })
                                    .unwrap_or(DebugTileSource::Depth {
                                        view: &depth.view,
                                        crop: 1.0,
                                    }),
                            ),
                            DebugView::TaaColor => Some(DebugTileSource::Color {
                                view: taa_output_view.as_ref().unwrap_or(color_view),
                            }),
                            DebugView::TaaHistory => Some(DebugTileSource::Color {
                                view: taa
                                    .as_ref()
                                    .map(|taa| taa.history_view())
                                    .unwrap_or(color_view),
                            }),
                            DebugView::SmaaEdges => Some(DebugTileSource::Color {
                                view: smaa
                                    .as_ref()
                                    .map(|smaa| smaa.edges_target())
                                    .unwrap_or(color_view),
                            }),
                            DebugView::SmaaBlend => Some(DebugTileSource::Color {
                                view: smaa
                                    .as_ref()
                                    .map(|smaa| smaa.blend_target())
                                    .unwrap_or(color_view),
                            }),
                            DebugView::FxaaInput => Some(DebugTileSource::Color {
                                view: post_ldr
                                    .as_ref()
                                    .map(|post_ldr| &post_ldr.view)
                                    .unwrap_or(color_view),
                            }),
                        };

                        if let Some(source) = source {
                            self.debug_view_renderer.record(
                                context.encoder,
                                context.device,
                                context.queue,
                                target_view,
                                stage,
                                source,
                                self.debug_exposure,
                                self.debug_channels,
                                self.debug_volume_slice,
                                self.scene_aspect(),
                                self.surface_composite(),
                            );
                        }
                    }
                },
            )
            .expect("render graph must be compiled before execution");

        if has_clouds {
            self.clouds.complete_frame();
        }

        // Close any timestamp slot the frame never reached, so the resolve
        // below can never read a value left by an earlier frame.
        timestamps.finish(&mut command_encoder);

        let taa_jittered = taa.is_some();
        if let Some(taa) = taa.as_mut() {
            taa.complete_frame(taa_view_projection, taa_camera_position);
        }
        self.smaa = smaa;
        self.taa = taa;

        // Depth is recorded at the internal render resolution, so it can only
        // be attached to the final target when no upscaling is in the way.
        let overlay_depth = (self.resolution == self.surface_resolution).then_some(&depth.view);
        if let Some(output) = output_view {
            let clear = SurfaceComposite::new(None, self.viewport_background).clear();
            let _pass = command_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Ignit::Render::OutputClear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        let overlay_commands = if let Some(overlay) = overlay {
            overlay(&mut command_encoder, overlay_depth)
        } else {
            Vec::new()
        };

        for timing in graph.timings() {
            match timing.pass {
                ScenePass::Shadow => shadow_ms = ms(timing.cpu),
                ScenePass::Sky => skybox_ms = ms(timing.cpu),
                ScenePass::Gbuffer
                | ScenePass::LightCulling
                | ScenePass::DeferredLighting
                | ScenePass::Reflections
                | ScenePass::ReflectionComposite
                | ScenePass::PlanarReflection
                | ScenePass::ReflectionProbe
                | ScenePass::Models => {
                    models_ms += ms(timing.cpu);
                }
                ScenePass::Clouds | ScenePass::CloudComposite => {
                    skybox_ms += ms(timing.cpu);
                }
                ScenePass::VolumetricInject => {
                    volumetrics_ms += ms(timing.cpu);
                }
                ScenePass::Bloom => models_ms += ms(timing.cpu),
                ScenePass::Glare => models_ms += ms(timing.cpu),
                ScenePass::Transparent => models_ms += ms(timing.cpu),
                ScenePass::Particles => models_ms += ms(timing.cpu),
                ScenePass::TaaMotion => models_ms += ms(timing.cpu),
                ScenePass::PrepareWorld => skybox_ms += ms(timing.cpu),
                ScenePass::Compute
                | ScenePass::ClearDepth
                | ScenePass::Tonemap
                | ScenePass::Taa
                | ScenePass::Fxaa
                | ScenePass::Smaa
                | ScenePass::DebugOverview
                | ScenePass::DebugView => {}
            }
        }
        self.render_graph = graph;

        // Resolve this frame's timestamps into the reserved staging buffer in the
        // same command encoder as the scene. This keeps the frame to one submit.
        if let (Some(slot), Some(timestamp_query_set)) = (timestamp_slot, &self.timestamp_query_set)
        {
            command_encoder.resolve_query_set(
                timestamp_query_set,
                0..TS_COUNT,
                &self.timestamp_resolve_buffer,
                0,
            );
            command_encoder.copy_buffer_to_buffer(
                &self.timestamp_resolve_buffer,
                0,
                &self.timestamp_staging_bufs[slot].buffer,
                0,
                TS_BUF_SIZE,
            );
        }

        let submit_start = Instant::now();
        // Overlay command buffers are recorded after the scene encoder but
        // submitted in the same call, keeping the frame to one `queue.submit`.
        queue.submit(std::iter::once(command_encoder.finish()).chain(overlay_commands));
        // The jittered view-projection is only meant for this frame's scene
        // submission. Restore the canonical camera buffer after submitting so
        // later frames, overlays and debug tools see the unjittered matrix.
        if taa_jittered {
            clear_camera_jitter(scene, &mut self.fallbacks.camera, queue);
        }
        let submit_ms = ms(submit_start.elapsed());
        let timestamp_readback_start = Instant::now();
        self.texture_pool.end_frame();

        // Register the asynchronous readback for this frame. The next
        // render poll()s completed slots and only reuses buffers whose map has
        // actually finished.
        if let Some(slot) = timestamp_slot {
            self.map_timestamp_readback(slot);
        }

        self.prev_cpu_timings = RendererCpuTimings {
            shadow_ms,
            skybox_ms,
            models_ms,
            volumetrics_ms,
            encode_ms: ms(submit_start - render_start),
            submit_ms,
            timestamp_readback_ms: ms(timestamp_readback_start.elapsed()),
        };
    }

    fn render_sky_box(
        &self,
        target_view: &TextureView,
        sky_box_shader: Option<&MaterialShader>,
        world_bind_group: Option<&BindGroup>,
        command_encoder: &mut CommandEncoder,
    ) {
        let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("RenderPass::SkyBox"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target_view,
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

        if let (Some(shader), Some(bind_group)) = (sky_box_shader, world_bind_group) {
            render_pass.set_pipeline(shader.pipeline());
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_models(
        &self,
        models: &[Arc<Model>],
        target_view: &TextureView,
        world_bind_group: &BindGroup,
        command_encoder: &mut CommandEncoder,
        cull: Option<&CullResources>,
        depth_view: &TextureView,
        draw: ModelDraw,
        camera_position: Option<Point3<f32>>,
    ) {
        let mut draws: Vec<(usize, usize, f32)> = Vec::new();

        for (model_index, model) in models.iter().enumerate() {
            let distance = match (model.instance_center(), camera_position) {
                (Some(center), Some(camera)) => (center - camera).magnitude2(),
                _ => 0.0,
            };

            for (material_index, material) in model.materials().iter().enumerate() {
                let include = match draw {
                    ModelDraw::ForwardOpaque => {
                        material.render_queue() == RenderQueue::Opaque
                            && material.gbuffer_pipeline().is_none()
                    }
                    ModelDraw::ForwardOpaqueAll => material.render_queue() == RenderQueue::Opaque,
                    ModelDraw::Transparent => material.render_queue() == RenderQueue::Transparent,
                };
                if include {
                    draws.push((model_index, material_index, distance));
                }
            }
        }

        if draws.is_empty() {
            return;
        }

        if draw == ModelDraw::Transparent {
            // Back-to-front for alpha blending.
            draws.sort_by(|a, b| b.2.total_cmp(&a.2));
        } else {
            // Front-to-back for lower G-buffer and forward overdraw.
            draws.sort_by(|a, b| a.2.total_cmp(&b.2));
        }

        let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some(match draw {
                ModelDraw::ForwardOpaque | ModelDraw::ForwardOpaqueAll => {
                    "Forward Model RenderPass"
                }
                ModelDraw::Transparent => "Transparent RenderPass",
            }),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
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

        for (model_index, material_index, _) in draws {
            let model = &models[model_index];
            let material = &model.materials()[material_index];

            render_pass.set_pipeline(material.pipeline());
            bind_and_draw_model(
                &mut render_pass,
                model,
                material,
                world_bind_group,
                cull,
                model_index,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_gbuffer_models(
        &self,
        models: &[Arc<Model>],
        gbuffer: &[ignit_render_graph::PooledTexture; 3],
        world_bind_group: &BindGroup,
        command_encoder: &mut CommandEncoder,
        cull: Option<&CullResources>,
        depth_view: &TextureView,
        camera_position: Option<Point3<f32>>,
    ) {
        let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("G-buffer RenderPass"),
            color_attachments: &[
                Some(RenderPassColorAttachment {
                    view: &gbuffer[0].view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &gbuffer[1].view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
                Some(RenderPassColorAttachment {
                    view: &gbuffer[2].view,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                }),
            ],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.0),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        let mut draws = Vec::new();
        for (model_index, model) in models.iter().enumerate() {
            let distance = match (model.instance_center(), camera_position) {
                (Some(center), Some(camera)) => (center - camera).magnitude2(),
                _ => 0.0,
            };
            for (material_index, material) in model.materials().iter().enumerate() {
                if material.render_queue() == RenderQueue::Opaque
                    && material.gbuffer_pipeline().is_some()
                {
                    draws.push((model_index, material_index, distance));
                }
            }
        }
        // Front-to-back for lower G-buffer overdraw.
        draws.sort_by(|a, b| a.2.total_cmp(&b.2));

        for (model_index, material_index, _) in draws {
            let model = &models[model_index];
            let material = &model.materials()[material_index];
            let Some(pipeline) = material.gbuffer_pipeline() else {
                continue;
            };

            render_pass.set_pipeline(pipeline);
            bind_and_draw_model(
                &mut render_pass,
                model,
                material,
                world_bind_group,
                cull,
                model_index,
            );
        }
    }

    /// Render the far side of closed deferred geometry into a depth-only
    /// target for the reflection trace.
    #[allow(clippy::too_many_arguments)]
    fn render_backface_depth_models(
        &self,
        models: &[Arc<Model>],
        world_bind_group: &BindGroup,
        command_encoder: &mut CommandEncoder,
        cull: Option<&CullResources>,
        camera_position: Option<Point3<f32>>,
        depth_view: &TextureView,
    ) {
        let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Reflection Backface Depth RenderPass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.0),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        for (model_index, model) in models.iter().enumerate() {
            // A model that encloses the camera (the first-person player
            // capsule) would draw its inward faces in front of every visible
            // surface. Those faces are culled from the main view and must not
            // be mistaken for the far side of scene geometry.
            let encloses_camera = camera_position.is_some_and(|camera| {
                model.instance_bounds().iter().any(|bound| {
                    let dx = bound[0] - camera.x;
                    let dy = bound[1] - camera.y;
                    let dz = bound[2] - camera.z;
                    dx * dx + dy * dy + dz * dz <= bound[3] * bound[3]
                })
            });
            if encloses_camera {
                continue;
            }
            for material in model.materials() {
                let Some(pipeline) = material.backface_depth_pipeline() else {
                    continue;
                };
                render_pass.set_pipeline(pipeline);
                bind_and_draw_model(
                    &mut render_pass,
                    model,
                    material,
                    world_bind_group,
                    cull,
                    model_index,
                );
            }
        }
    }

    fn clear_depth(&self, command_encoder: &mut CommandEncoder, depth_view: &TextureView) {
        let _ = command_encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("ClearDepth RenderPass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.0),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    /// Renders 2D geometry (solid-color shapes) on top of the existing scene.
    ///
    /// Call this after `render()` to add 2D overlays.
    /// The 2D content is rendered with alpha blending and no depth testing.
    pub fn render_2d(
        &self,
        renderer_2d: &crate::Renderer2D,
        bind_group: &BindGroup,
        vertices: &[ignit_2d::Vertex2D],
        target_view: &TextureView,
        device: &Device,
        queue: &Queue,
    ) {
        if vertices.is_empty() {
            return;
        }

        let mut command_encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Ignit::Render2D::Encoder"),
        });

        {
            let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("RenderPass::2D"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: Operations {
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

            // Upload vertex data
            let byte_data = unsafe {
                std::slice::from_raw_parts(
                    vertices.as_ptr() as *const u8,
                    std::mem::size_of_val(vertices),
                )
            };
            queue.write_buffer(renderer_2d.vertex_buffer(), 0, byte_data);

            render_pass.set_pipeline(renderer_2d.pipeline());
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.set_vertex_buffer(0, renderer_2d.vertex_buffer().slice(..));
            render_pass.draw(0..vertices.len() as u32, 0..1);
        }

        queue.submit(std::iter::once(command_encoder.finish()));
    }

    /// Renders UI backgrounds (SDF rounded rectangles) on top of the existing scene.
    ///
    /// Call this after `render()` to add UI elements.
    /// The UI content is rendered with alpha blending and no depth testing.
    pub fn render_ui(
        &self,
        ui_renderer: &crate::UiRenderer,
        vertices: &[ignit_2d::Vertex2D],
        target_view: &TextureView,
        device: &Device,
        queue: &Queue,
    ) {
        if vertices.is_empty() {
            return;
        }

        let mut command_encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Ignit::RenderUI::Encoder"),
        });

        {
            let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("RenderPass::UI"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: Operations {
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

            // Upload vertex data
            let byte_data = unsafe {
                std::slice::from_raw_parts(
                    vertices.as_ptr() as *const u8,
                    std::mem::size_of_val(vertices),
                )
            };
            queue.write_buffer(ui_renderer.vertex_buffer(), 0, byte_data);

            render_pass.set_pipeline(ui_renderer.pipeline());
            render_pass.set_vertex_buffer(0, ui_renderer.vertex_buffer().slice(..));
            render_pass.draw(0..vertices.len() as u32, 0..1);
        }

        queue.submit(std::iter::once(command_encoder.finish()));
    }

    /// Renders text (SDF) on top of the existing scene.
    ///
    /// Call this after `render()` to add text labels.
    /// The text is rendered with alpha blending and no depth testing.
    pub fn render_text(
        &self,
        text_renderer: &crate::TextRenderer,
        atlas_bind_group: &BindGroup,
        vertices: &[ignit_2d::Vertex2D],
        target_view: &TextureView,
        device: &Device,
        queue: &Queue,
    ) {
        if vertices.is_empty() || !text_renderer.has_atlas() {
            return;
        }

        let mut command_encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Ignit::RenderText::Encoder"),
        });

        {
            let mut render_pass = command_encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("RenderPass::Text"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: Operations {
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

            // Upload vertex data
            let byte_data = unsafe {
                std::slice::from_raw_parts(
                    vertices.as_ptr() as *const u8,
                    std::mem::size_of_val(vertices),
                )
            };
            queue.write_buffer(text_renderer.vertex_buffer(), 0, byte_data);

            render_pass.set_pipeline(text_renderer.pipeline());
            render_pass.set_bind_group(1, atlas_bind_group, &[]);
            render_pass.set_vertex_buffer(0, text_renderer.vertex_buffer().slice(..));
            render_pass.draw(0..vertices.len() as u32, 0..1);
        }

        queue.submit(std::iter::once(command_encoder.finish()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_color_uses_r11b10_only_when_the_adapter_can_render_it() {
        assert_eq!(
            preferred_scene_color_format(Features::empty()),
            SCENE_COLOR_FORMAT
        );
        assert_eq!(
            preferred_scene_color_format(Features::RG11B10UFLOAT_RENDERABLE),
            TextureFormat::Rg11b10Ufloat
        );
    }

    #[test]
    fn probe_capture_adapts_to_camera_and_scene_changes() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Rgba8UnormSrgb,
            Vector2::new(64, 64),
            &device,
            &queue,
        );
        let scene = RenderScene::default();
        let position = Point3::new(0.0, 1.0, 2.0);
        assert!(renderer.probe_capture_due(&scene, position, 0.1, 100.0));
        renderer.frame_index = 1;
        assert!(!renderer.probe_capture_due(&scene, position, 0.1, 100.0));
        renderer.frame_index = 3;
        assert!(!renderer.probe_capture_due(&scene, position, 0.1, 100.0));
        renderer.frame_index = 4;
        assert!(renderer.probe_capture_due(&scene, position, 0.1, 100.0));
        renderer.frame_index = 5;
        assert!(renderer.probe_capture_due(&scene, Point3::new(1.0, 1.0, 2.0), 0.1, 100.0));
    }

    #[test]
    fn planar_params_pack_multiple_reflectors() {
        let planars = [
            PlanarReflection {
                plane_point: Vector3::new(0.0, 0.0, 0.0),
                plane_normal: Vector3::new(0.0, 1.0, 0.0),
                plane_tolerance: 0.05,
            },
            PlanarReflection {
                plane_point: Vector3::new(-17.6, 1.5, -1.8),
                plane_normal: Vector3::new(0.0, 0.0, 1.0),
                plane_tolerance: 0.05,
            },
        ];
        let bytes = planar_params_bytes(&planars, 0.12, 0.45, 1.0);

        let f32_at =
            |slot: usize| f32::from_le_bytes(bytes[slot * 4..slot * 4 + 4].try_into().unwrap());
        assert_eq!(bytes.len(), 160);
        assert_eq!(f32_at(0), 0.0);
        assert_eq!(f32_at(1), 0.0);
        assert_eq!(f32_at(2), 0.0);
        assert_eq!(f32_at(3), 1.0);
        assert_eq!(f32_at(4), -17.6);
        assert_eq!(f32_at(5), 1.5);
        assert_eq!(f32_at(6), -1.8);
        assert_eq!(f32_at(7), 1.0);
        assert_eq!(f32_at(17), 1.0);
        assert_eq!(f32_at(19), 0.05);
        assert_eq!(f32_at(22), 1.0);
        assert_eq!(f32_at(23), 0.05);
        assert_eq!(f32_at(32), 0.12);
        assert_eq!(f32_at(33), 0.45);
        assert_eq!(f32_at(34), 1.0);
        assert_eq!(u32::from_le_bytes(bytes[144..148].try_into().unwrap()), 2);
    }

    fn graph_order(
        anti_aliasing: AntiAliasing,
        has_deferred: bool,
        has_forward_opaque: bool,
        has_transparent: bool,
        has_volumetrics: bool,
    ) -> Vec<&'static str> {
        graph_order_with_bloom(
            anti_aliasing,
            has_deferred,
            has_forward_opaque,
            has_transparent,
            has_volumetrics,
            false,
            false,
        )
    }

    fn graph_order_with_bloom(
        anti_aliasing: AntiAliasing,
        has_deferred: bool,
        has_forward_opaque: bool,
        has_transparent: bool,
        has_volumetrics: bool,
        has_bloom: bool,
        has_glare: bool,
    ) -> Vec<&'static str> {
        graph_order_with_reflections(
            anti_aliasing,
            has_deferred,
            has_forward_opaque,
            has_transparent,
            has_volumetrics,
            has_bloom,
            has_glare,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn graph_order_with_reflections(
        anti_aliasing: AntiAliasing,
        has_deferred: bool,
        has_forward_opaque: bool,
        has_transparent: bool,
        has_volumetrics: bool,
        has_bloom: bool,
        has_glare: bool,
        has_reflections: bool,
    ) -> Vec<&'static str> {
        let mut graph = RenderGraph::new();
        add_scene_passes(
            &mut graph,
            anti_aliasing,
            has_deferred,
            has_forward_opaque,
            has_transparent,
            false,
            has_volumetrics,
            has_bloom,
            has_glare,
            has_reflections,
            false,
            false,
        );
        graph.compile().unwrap();
        graph
            .ordered_passes()
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
    }

    #[test]
    fn scene_graph_with_forward_opaque_clears_depth_first() {
        assert_eq!(
            graph_order(AntiAliasing::Off, false, true, false, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "clear-depth",
                "models",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_with_deferred_opaque_skips_forward_models() {
        assert_eq!(
            graph_order(AntiAliasing::Off, true, false, false, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "tonemap"
            ]
        );
    }

    #[test]
    fn glare_aspect_follows_inset_scene_viewport() {
        let surface = Vector2::new(1280, 720);
        assert!((glare_display_aspect(None, surface) - 1280.0 / 720.0).abs() < 1.0e-6);
        let viewport = SceneViewportRect::new(200, 40, 800, 600);
        assert!((glare_display_aspect(Some(viewport), surface) - 800.0 / 600.0).abs() < 1.0e-6);
    }

    #[test]
    fn scene_graph_with_fxaa_adds_post_pass() {
        assert_eq!(
            graph_order(AntiAliasing::Fxaa, true, false, false, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "tonemap",
                "fxaa"
            ]
        );
    }

    #[test]
    fn scene_graph_with_smaa_adds_post_pass() {
        assert_eq!(
            graph_order(AntiAliasing::Smaa, true, false, false, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "tonemap",
                "smaa"
            ]
        );
    }

    #[test]
    fn scene_graph_with_taa_resolves_before_tonemap() {
        assert_eq!(
            graph_order(AntiAliasing::Taa, true, false, false, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "taa-motion",
                "taa",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_with_smaa_and_volumetrics_orders_post_chain() {
        assert_eq!(
            graph_order(AntiAliasing::Smaa, true, false, true, true),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "transparent",
                "volumetric-inject",
                "tonemap",
                "smaa"
            ]
        );
    }

    #[test]
    fn scene_graph_runs_bloom_before_tonemap() {
        assert_eq!(
            graph_order_with_bloom(AntiAliasing::Off, true, false, true, false, true, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "transparent",
                "bloom",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_runs_glare_before_bloom_and_reflections() {
        assert_eq!(
            graph_order_with_bloom(AntiAliasing::Off, true, false, true, false, true, true),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "transparent",
                "glare",
                "bloom",
                "tonemap"
            ]
        );
        assert_eq!(
            graph_order_with_reflections(
                AntiAliasing::Off,
                true,
                true,
                true,
                false,
                true,
                true,
                true
            ),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "models",
                "transparent",
                "reflection-probe",
                "glare",
                "reflections",
                "reflection-composite",
                "bloom",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_hybrid_runs_deferred_then_forward_and_transparent() {
        assert_eq!(
            graph_order(AntiAliasing::Off, true, true, true, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "models",
                "transparent",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_with_only_transparency_clears_depth_first() {
        assert_eq!(
            graph_order(AntiAliasing::Off, false, false, true, false),
            [
                "shadow",
                "prepare-world",
                "sky",
                "clear-depth",
                "transparent",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_runs_volumetrics_before_tonemap() {
        assert_eq!(
            graph_order(AntiAliasing::Off, true, false, true, true),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "transparent",
                "volumetric-inject",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_runs_reflections_after_transparent_before_post() {
        assert_eq!(
            graph_order_with_reflections(
                AntiAliasing::Off,
                true,
                true,
                true,
                false,
                false,
                false,
                true
            ),
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "models",
                "transparent",
                "reflection-probe",
                "reflections",
                "reflection-composite",
                "tonemap"
            ]
        );
    }

    #[test]
    fn scene_graph_skips_reflections_without_deferred() {
        let order = graph_order_with_reflections(
            AntiAliasing::Off,
            false,
            true,
            false,
            false,
            false,
            false,
            true,
        );
        assert!(!order.contains(&"reflections"));
        assert!(!order.contains(&"reflection-composite"));
    }

    #[test]
    fn scene_graph_runs_clouds_before_composite_and_post() {
        let mut graph = RenderGraph::new();
        add_scene_passes(
            &mut graph,
            AntiAliasing::Off,
            true,
            false,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
        );
        graph.compile().unwrap();

        let order: Vec<&str> = graph.ordered_passes().map(|(_, name)| name).collect();
        assert_eq!(
            order,
            [
                "shadow",
                "prepare-world",
                "sky",
                "gbuffer",
                "light-culling",
                "deferred-lighting",
                "transparent",
                "clouds",
                "cloud-composite",
                "tonemap",
            ]
        );
    }

    #[test]
    fn renderer_renders_volumetric_clouds_and_accumulates_history_on_noop_backend() {
        use cgmath::Quaternion;
        use ignit_ecs_bridge::{ActiveCamera, CameraStore};

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer cloud noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let mut world = ignit_ecs::World::new();
        world.insert_resource(ignit_ecs_bridge::CloudSettings {
            mode: ignit_ecs_bridge::CloudMode::Volume,
            ..Default::default()
        });
        world.insert_resource(ignit_ecs_bridge::EnvironmentDescriptorLast(Some(
            ignit_world_environment::WorldEnvironmentDescriptor::Generated {
                cube_face_size: 32,
                sampling_type:
                    ignit_world_environment::WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
                custom_specular_mip_level_count: None,
                parameters: None,
                dynamic: false,
            },
        )));
        let camera = Camera::new(
            Point3::new(0.0, 1.0, 5.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            45.0,
            16.0 / 9.0,
            0.1,
            100.0,
            2.2,
            &device,
            &queue,
        );
        let camera_entity = world.spawn_entity();
        let mut cameras = CameraStore::new();
        cameras.insert(camera_entity.index, Arc::new(RwLock::new(camera)));
        world.insert_resource(cameras);
        world.insert_resource(ActiveCamera(camera_entity));
        let scene = RenderScene::from_world(&world);
        assert!(scene.clouds.is_some());

        for _ in 0..2 {
            renderer.render(
                &target,
                &scene,
                &device,
                &queue,
                None,
                &std::collections::HashSet::new(),
                None,
            );
        }

        let names = renderer
            .render_graph
            .ordered_passes()
            .map(|(_, name)| name)
            .collect::<Vec<_>>();
        assert!(names.contains(&"clouds"));
        assert!(names.contains(&"cloud-composite"));
        assert!(
            names.iter().position(|name| *name == "clouds")
                < names.iter().position(|name| *name == "cloud-composite")
        );
        assert!(
            names.iter().position(|name| *name == "cloud-composite")
                < names.iter().position(|name| *name == "tonemap")
        );
        assert!(renderer.clouds.history_is_valid());
    }

    #[test]
    fn renderer_creates_pipelines_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        renderer.enable_shadows(&device, &queue, 4, 256);
    }

    #[test]
    fn renderer_hidden_scene_still_records_overlays() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let make_view = |label: &str| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: 320,
                        height: 180,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: TextureFormat::Bgra8UnormSrgb,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let scene_target = make_view("Renderer hidden scene target");
        let output = make_view("Renderer hidden output");
        renderer.set_scene_visible(false);
        assert!(!renderer.scene_visible());

        let called = std::cell::Cell::new(false);
        let mut overlay = |_encoder: &mut wgpu::CommandEncoder,
                           _depth: Option<&wgpu::TextureView>| {
            called.set(true);
            Vec::new()
        };
        let dirty = std::collections::HashSet::new();
        renderer.render_to(
            &scene_target,
            Some(&output),
            &RenderScene::default(),
            &device,
            &queue,
            None,
            &dirty,
            Some(&mut overlay),
        );
        assert!(called.get());
    }

    #[test]
    fn renderer_records_compute_before_the_scene() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer compute noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let called = std::cell::Cell::new(false);
        let mut compute = |_encoder: &mut wgpu::CommandEncoder| called.set(true);
        let world = ignit_ecs::World::new();
        let scene = RenderScene::from_world(&world);

        renderer.render_with_compute(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
            Some(&mut compute),
        );

        assert!(called.get());
        assert_eq!(
            renderer
                .render_graph
                .ordered_passes()
                .map(|(_, name)| name)
                .next(),
            Some("compute")
        );
    }

    #[test]
    fn renderer_renders_debug_views_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer debug-view noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let world = ignit_ecs::World::new();
        let scene = RenderScene::from_world(&world);
        // Bloom enabled so the bloom debug view binds its real half-resolution
        // target instead of the scene-color fallback.
        renderer.set_bloom(true, 1.0, 1.0);
        for debug_view in DebugView::ALL {
            renderer.set_debug_view(debug_view);
            renderer.render(
                &target,
                &scene,
                &device,
                &queue,
                None,
                &std::collections::HashSet::new(),
                None,
            );

            let has_debug_pass = renderer
                .render_graph
                .ordered_passes()
                .any(|(_, name)| name == "debug-view");
            assert_eq!(has_debug_pass, debug_view != DebugView::Off);
        }
    }

    #[test]
    fn renderer_records_the_debug_overview_only_when_enabled() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer debug-overview noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let scene = RenderScene::from_world(&ignit_ecs::World::new());

        for enabled in [true, false] {
            renderer.set_debug_overview(enabled);
            renderer.render(
                &target,
                &scene,
                &device,
                &queue,
                None,
                &std::collections::HashSet::new(),
                None,
            );
            let has_pass = renderer
                .render_graph
                .ordered_passes()
                .any(|(_, name)| name == "debug-overview");
            assert_eq!(has_pass, enabled);
        }
    }

    #[test]
    fn renderer_renders_smaa_and_volumetrics_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        renderer.set_anti_aliasing(AntiAliasing::Smaa);
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let mut world = ignit_ecs::World::new();
        world.insert_resource(ignit_ecs_bridge::VolumetricSettings {
            enabled: true,
            quality: ignit_ecs_bridge::VolumetricQuality::Low,
            ..Default::default()
        });
        let scene = RenderScene::from_world(&world);
        renderer.render(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
        );
    }

    #[test]
    fn renderer_renders_bloom_chain_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        renderer.set_bloom(true, 1.0, 1.0);
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer bloom noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let world = ignit_ecs::World::new();
        let scene = RenderScene::from_world(&world);
        renderer.render(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
        );

        let has_bloom_pass = renderer
            .render_graph
            .ordered_passes()
            .any(|(_, name)| name == "bloom");
        assert!(has_bloom_pass);
    }

    #[test]
    fn renderer_renders_volumetrics_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let mut world = ignit_ecs::World::new();
        world.insert_resource(ignit_ecs_bridge::VolumetricSettings {
            enabled: true,
            ..Default::default()
        });
        let scene = RenderScene::from_world(&world);
        renderer.render(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
        );
    }

    #[test]
    fn renderer_accumulates_volumetric_history_on_noop_backend() {
        use cgmath::Quaternion;
        use ignit_ecs_bridge::{ActiveCamera, CameraStore};

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer temporal noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let mut world = ignit_ecs::World::new();
        world.insert_resource(ignit_ecs_bridge::VolumetricSettings {
            enabled: true,
            ..Default::default()
        });
        let camera = Camera::new(
            Point3::new(0.0, 1.0, 5.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            45.0,
            16.0 / 9.0,
            0.1,
            100.0,
            2.2,
            &device,
            &queue,
        );
        let camera_entity = world.spawn_entity();
        let mut cameras = CameraStore::new();
        cameras.insert(camera_entity.index, Arc::new(RwLock::new(camera)));
        world.insert_resource(cameras);
        world.insert_resource(ActiveCamera(camera_entity));

        let scene = RenderScene::from_world(&world);
        for _ in 0..2 {
            renderer.render(
                &target,
                &scene,
                &device,
                &queue,
                None,
                &std::collections::HashSet::new(),
                None,
            );
        }
    }

    #[test]
    fn renderer_renders_with_taa_on_noop_backend() {
        use cgmath::Quaternion;
        use ignit_ecs_bridge::{ActiveCamera, CameraStore};

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        renderer.set_anti_aliasing(AntiAliasing::Taa);

        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer TAA noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let mut world = ignit_ecs::World::new();
        let camera = Camera::new(
            Point3::new(0.0, 1.0, 5.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            45.0,
            16.0 / 9.0,
            0.1,
            100.0,
            2.2,
            &device,
            &queue,
        );
        let camera_entity = world.spawn_entity();
        let mut cameras = CameraStore::new();
        cameras.insert(camera_entity.index, Arc::new(RwLock::new(camera)));
        world.insert_resource(cameras);
        world.insert_resource(ActiveCamera(camera_entity));

        let scene = RenderScene::from_world(&world);
        // Two frames so the second frame consumes the first frame's history.
        for _ in 0..2 {
            renderer.render(
                &target,
                &scene,
                &device,
                &queue,
                None,
                &std::collections::HashSet::new(),
                None,
            );
        }

        assert!(renderer.taa.is_some());
        let names = renderer
            .render_graph
            .ordered_passes()
            .map(|(_, name)| name)
            .collect::<Vec<_>>();
        assert!(names.contains(&"taa"));
        assert!(
            names.iter().position(|name| *name == "taa")
                < names.iter().position(|name| *name == "tonemap")
        );

        // Resizing invalidates history and recreates the targets.
        renderer.change_resolution(Vector2::new(160, 90), &device, &queue);
        assert!(renderer.taa.is_some());
    }

    #[test]
    fn renderer_renders_with_smaa_on_noop_backend() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(320, 180),
            &device,
            &queue,
        );
        renderer.set_anti_aliasing(AntiAliasing::Smaa);

        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer noop target"),
                size: wgpu::Extent3d {
                    width: 320,
                    height: 180,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let world = ignit_ecs::World::new();
        let scene = RenderScene::from_world(&world);
        renderer.render(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
        );
    }

    #[test]
    fn renderer_upscales_a_scaled_scene_to_the_native_surface() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let surface_size = Vector2::new(320, 180);
        let mut renderer = Renderer::new(
            TextureFormat::Bgra8UnormSrgb,
            Vector2::new(160, 90),
            &device,
            &queue,
        );
        renderer.set_surface_resolution(surface_size);
        renderer.set_anti_aliasing(AntiAliasing::Off);

        assert_eq!(renderer.render_resolution(), Vector2::new(160, 90));
        assert_eq!(renderer.surface_resolution(), surface_size);

        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Renderer scaled noop target"),
                size: wgpu::Extent3d {
                    width: surface_size.x,
                    height: surface_size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());

        let world = ignit_ecs::World::new();
        let scene = RenderScene::from_world(&world);
        renderer.render(
            &target,
            &scene,
            &device,
            &queue,
            None,
            &std::collections::HashSet::new(),
            None,
        );
    }

    #[test]
    fn reflection_matrix_mirrors_across_the_plane() {
        let plane_point = Vector3::new(0.0, 3.0, 0.0);
        let normal = Vector3::new(0.0, 1.0, 0.0);
        let mirror = reflection_matrix(plane_point, normal);

        // Points on the plane stay put.
        let on_plane = mirror * Point3::new(4.0, 3.0, -2.0).to_homogeneous();
        assert!((on_plane.x - 4.0).abs() < 1.0e-5);
        assert!((on_plane.y - 3.0).abs() < 1.0e-5);
        assert!((on_plane.z + 2.0).abs() < 1.0e-5);

        // Points above the plane move below it, mirrored in Y.
        let above = mirror * Point3::new(0.0, 8.0, 0.0).to_homogeneous();
        assert!((above.y + 2.0).abs() < 1.0e-5);

        // Applying the mirror twice is the identity.
        let twice = mirror * mirror;
        let restored = twice * Point3::new(1.0, 9.0, 2.0).to_homogeneous();
        assert!((restored.x - 1.0).abs() < 1.0e-5);
        assert!((restored.y - 9.0).abs() < 1.0e-5);
        assert!((restored.z - 2.0).abs() < 1.0e-5);
    }

    #[test]
    fn particle_pass_runs_after_transparent_and_before_post() {
        let mut graph = RenderGraph::new();
        add_scene_passes(
            &mut graph,
            AntiAliasing::Off,
            true,
            false,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
        );
        graph.compile().unwrap();
        let order: Vec<&str> = graph.ordered_passes().map(|(_, name)| name).collect();
        let transparent = order
            .iter()
            .position(|name| *name == "transparent")
            .unwrap();
        let particles = order.iter().position(|name| *name == "particles").unwrap();
        let tonemap = order.iter().position(|name| *name == "tonemap").unwrap();
        assert!(transparent < particles);
        assert!(particles < tonemap);
    }

    #[test]
    fn planar_reflection_runs_between_prepare_world_and_the_trace() {
        let mut graph = RenderGraph::new();
        add_scene_passes(
            &mut graph,
            AntiAliasing::Off,
            true,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            true,
            false,
        );
        graph.compile().unwrap();

        let order: Vec<&str> = graph.ordered_passes().map(|(_, name)| name).collect();
        let prepare = order
            .iter()
            .position(|name| *name == "prepare-world")
            .unwrap();
        let planar = order
            .iter()
            .position(|name| *name == "planar-reflection")
            .unwrap();
        let trace = order
            .iter()
            .position(|name| *name == "reflections")
            .unwrap();

        assert!(prepare < planar);
        assert!(planar < trace);
    }
}
