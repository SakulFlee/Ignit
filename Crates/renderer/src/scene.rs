//! ECS → renderer extraction.
//!
//! [`RenderScene`] is the boundary between the ECS world and the renderer. It
//! owns cheap `Arc`/`wgpu::Buffer` clones for one frame, so the renderer never
//! reaches into the ECS and never keeps borrowed component-store data alive
//! across a render pass.
//!
//! Animation support will extend this snapshot with per-instance bone
//! matrices and previous-frame transforms. Keeping those additions here means
//! the render passes can stay animation-agnostic.

use std::sync::{Arc, RwLock};

use cgmath::{InnerSpace, Matrix4, Point3, Vector3};
use ignit_camera::Camera;
use ignit_ecs::World;
use ignit_ecs_bridge::{
    ActiveCamera, CameraStore, EnvironmentGpuResource, LightBufferResource, LightDescriptor,
    LightSlotIndex, MAX_PLANAR_REFLECTORS, ModelRealization, PlanarReflectionPlane,
    PlanarReflectionSettings, Position, VolumetricSettings,
};
use ignit_light::LightType;
use ignit_model::Model;
use ignit_shadow::{ShadowCaster, ShadowLightInfo};
use ignit_world_environment::WorldEnvironment;
use wgpu::Buffer;

/// Maximum number of point/spot lights considered for screen-space glare.
pub const MAX_GLARE_LIGHTS: usize = 32;

/// A positional light used by the tonemap's screen-space glare.
#[derive(Debug, Clone, Copy)]
pub struct GlareLight {
    /// World-space light position.
    pub position: Vector3<f32>,
    /// Linear light color.
    pub color: Vector3<f32>,
    /// Light intensity.
    pub intensity: f32,
    /// Spot direction, unused for point lights.
    pub direction: Vector3<f32>,
    /// Whether this is a spot light.
    pub is_spot: bool,
    /// Spot outer cone half-angle in radians.
    pub outer_cone_angle: f32,
    /// Stable per-light seed for deterministic glare orientation.
    pub seed: f32,
}

/// A camera snapshot for one view.
///
/// The buffer is a cheap clone of the camera's uniform buffer (wgpu buffers are
/// reference-counted). The matrices are copied so the renderer does not have to
/// hold the camera lock while recording a frame.
#[derive(Debug)]
pub struct RenderCamera {
    /// The realized camera. Kept alive so `source_id` stays unique for the
    /// lifetime of the bind-group cache.
    source: Arc<RwLock<Camera>>,
    /// GPU uniform buffer with the current camera data.
    pub buffer: Buffer,
    /// Perspective view-projection matrix, used for shadow cascades.
    pub perspective_view_projection: Matrix4<f32>,
    /// Unjittered projection matrix, used to build the planar mirror camera.
    pub projection_matrix: Matrix4<f32>,
    /// World-to-view matrix, used for temporal reprojection.
    pub view_matrix: Matrix4<f32>,
    /// World-space camera position, used to sort transparent draws.
    pub position: Point3<f32>,
    /// Camera near plane.
    pub near: f32,
    /// Camera far plane.
    pub far: f32,
    /// Whether the camera uses a perspective projection.
    pub projection_is_perspective: bool,
}

impl RenderCamera {
    /// Returns the GPU uniform buffer containing this camera's data.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Stable identity of the realized camera, used to cache bind groups.
    pub fn source_id(&self) -> usize {
        Arc::as_ptr(&self.source) as usize
    }

    /// Keeps the camera alive while a cached bind group references its buffer.
    pub(crate) fn source(&self) -> Arc<RwLock<Camera>> {
        Arc::clone(&self.source)
    }
}

/// A planar reflector extracted from the ECS.
///
/// The renderer mirrors the active camera across this plane and renders the
/// scene from below it. Surfaces on the plane sample that offscreen view instead
/// of the screen-space trace, which keeps their reflection when it leaves the
/// camera frustum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanarReflection {
    /// A point on the reflector plane in world space.
    pub plane_point: Vector3<f32>,
    /// Unit normal pointing toward the reflective side.
    pub plane_normal: Vector3<f32>,
    /// Distance from the plane within which a surface counts as a reflector.
    pub plane_tolerance: f32,
}

/// Everything the renderer needs from the ECS for one frame.
///
/// This is deliberately a snapshot: all references are owned (`Arc` or wgpu
/// handles), so it can be handed to the renderer without keeping component
/// stores borrowed.
#[derive(Default)]
pub struct RenderScene {
    /// Active camera, if one has been realized yet.
    pub camera: Option<RenderCamera>,
    /// Unified light storage buffer.
    pub light_buffer: Option<Arc<Buffer>>,
    /// Active world environment (IBL textures + skybox shader).
    pub environment: Option<Arc<WorldEnvironment>>,
    /// Realized models and their instances.
    pub models: Vec<Arc<Model>>,
    /// Shadow-casting lights for this frame.
    pub shadow_lights: Vec<ShadowLightInfo>,
    /// Number of active lights in `light_buffer`.
    pub light_count: u32,
    /// Positional lights used for screen-space glare.
    pub glare_lights: Vec<GlareLight>,
    /// Optional volumetric lighting/fog settings.
    pub volumetrics: Option<VolumetricSettings>,
    /// Planar reflectors used for offscreen mirror reflections.
    pub planar_reflections: Vec<PlanarReflection>,
    /// Comparison taps used by shadowed shading.
    pub shadow_pcf_taps: u32,
}

impl RenderScene {
    /// Build a render snapshot from the ECS world.
    pub fn from_world(world: &World) -> Self {
        Self {
            camera: extract_camera(world),
            light_buffer: world
                .get_resource::<LightBufferResource>()
                .and_then(|resource| resource.0.clone()),
            environment: world
                .get_resource::<EnvironmentGpuResource>()
                .and_then(|resource| resource.0.clone()),
            models: collect_models(world),
            shadow_lights: collect_shadow_lights(world),
            light_count: world
                .get_component_store::<LightDescriptor>()
                .map(|store| store.dense.len() as u32)
                .unwrap_or(0),
            glare_lights: collect_glare_lights(world),
            volumetrics: world.get_resource::<VolumetricSettings>().map(|s| *s),
            planar_reflections: extract_planar_reflections(world),
            shadow_pcf_taps: world
                .get_resource::<ignit_ecs_bridge::ShadowSettings>()
                .map(|settings| settings.pcf.taps())
                .unwrap_or(9),
        }
    }
}

fn extract_camera(world: &World) -> Option<RenderCamera> {
    let active_camera = world.get_resource::<ActiveCamera>()?;
    let camera_store = world.get_resource::<CameraStore>()?;
    let camera = camera_store.get(active_camera.0.index)?;
    let camera_guard = camera.read().ok()?;

    Some(RenderCamera {
        source: Arc::clone(camera),
        buffer: camera_guard.camera_buffer().clone(),
        perspective_view_projection: *camera_guard.perspective_view_projection_matrix(),
        projection_matrix: *camera_guard.projection_matrix(),
        view_matrix: *camera_guard.view_matrix(),
        position: camera_guard.position(),
        near: camera_guard.near(),
        far: camera_guard.far(),
        projection_is_perspective: camera_guard.is_perspective(),
    })
}

fn planar_reflection_from_plane(
    plane_point: [f32; 3],
    plane_normal: [f32; 3],
    plane_tolerance: f32,
) -> Option<PlanarReflection> {
    let normal = Vector3::new(plane_normal[0], plane_normal[1], plane_normal[2]);
    // A zero normal would produce a degenerate mirror matrix.
    if normal.magnitude2() < 1.0e-8 {
        return None;
    }

    Some(PlanarReflection {
        plane_point: Vector3::new(plane_point[0], plane_point[1], plane_point[2]),
        plane_normal: normal.normalize(),
        plane_tolerance: plane_tolerance.max(0.0),
    })
}

fn extract_planar_reflections(world: &World) -> Vec<PlanarReflection> {
    let Some(settings) = world.get_resource::<PlanarReflectionSettings>() else {
        return Vec::new();
    };
    if !settings.enabled {
        return Vec::new();
    }

    let mut reflections = Vec::with_capacity(MAX_PLANAR_REFLECTORS);
    if let Some(primary) = planar_reflection_from_plane(
        settings.plane_point,
        settings.plane_normal,
        settings.plane_tolerance,
    ) {
        reflections.push(primary);
    }
    for PlanarReflectionPlane {
        plane_point,
        plane_normal,
        plane_tolerance,
    } in &settings.extra_planes
    {
        if reflections.len() >= MAX_PLANAR_REFLECTORS {
            break;
        }
        if let Some(plane) =
            planar_reflection_from_plane(*plane_point, *plane_normal, *plane_tolerance)
        {
            reflections.push(plane);
        }
    }
    reflections
}

fn collect_models(world: &World) -> Vec<Arc<Model>> {
    let Some(realizations) = world.get_component_store::<ModelRealization>() else {
        return Vec::new();
    };

    realizations
        .dense
        .iter()
        .filter_map(|&entity_id| {
            let index = realizations.sparse.get(entity_id).copied().flatten()?;
            Some(Arc::clone(&realizations.components[index].0))
        })
        .collect()
}

/// Collect point and spot lights for screen-space glare.
fn collect_glare_lights(world: &World) -> Vec<GlareLight> {
    let Some(descriptors) = world.get_component_store::<LightDescriptor>() else {
        return Vec::new();
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return Vec::new();
    };

    let mut lights = Vec::new();
    for &entity_id in descriptors.dense.as_slice() {
        let Some(descriptor_index) = descriptors.sparse.get(entity_id).copied().flatten() else {
            continue;
        };
        let Some(position_index) = positions.sparse.get(entity_id).copied().flatten() else {
            continue;
        };

        let descriptor = &descriptors.components[descriptor_index];
        let (intensity, direction, is_spot, outer_cone_angle) = match &descriptor.light_type {
            LightType::Point { intensity } => (*intensity, Vector3::new(0.0, 0.0, 0.0), false, 0.0),
            LightType::Spot {
                intensity,
                outer_cone_angle,
                ..
            } => (*intensity, descriptor.direction, true, *outer_cone_angle),
            LightType::Directional { .. } => continue,
        };
        if intensity <= 0.0 {
            continue;
        }

        let position = positions.components[position_index].0;
        lights.push(GlareLight {
            position: Vector3::new(position.x, position.y, position.z),
            color: descriptor.color,
            intensity,
            direction,
            is_spot,
            outer_cone_angle,
            seed: entity_id as f32,
        });

        if lights.len() == MAX_GLARE_LIGHTS {
            break;
        }
    }

    lights
}

/// Collect shadow-casting light info from ECS.
fn collect_shadow_lights(world: &World) -> Vec<ShadowLightInfo> {
    let Some(descriptors) = world.get_component_store::<LightDescriptor>() else {
        return Vec::new();
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return Vec::new();
    };
    let Some(casters) = world.get_component_store::<ShadowCaster>() else {
        return Vec::new();
    };

    let slot_indices = world.get_component_store::<LightSlotIndex>();
    let has_slot_store = slot_indices.is_some();

    let mut lights = Vec::new();
    let mut fallback_counter = 0u32;

    for &entity_id in descriptors.dense.as_slice() {
        let Some(descriptor_index) = descriptors.sparse.get(entity_id).copied().flatten() else {
            continue;
        };
        let descriptor = &descriptors.components[descriptor_index];

        let Some(caster_index) = casters.sparse.get(entity_id).copied().flatten() else {
            continue;
        };
        if !casters.components[caster_index].enabled {
            continue;
        }

        let Some(position_index) = positions.sparse.get(entity_id).copied().flatten() else {
            continue;
        };

        let caster = &casters.components[caster_index];
        let position = &positions.components[position_index];
        let (light_type, outer_cone_angle) = match descriptor.light_type {
            LightType::Point { .. } => (0, 0.0),
            LightType::Directional { .. } => (1, 0.0),
            LightType::Spot {
                outer_cone_angle, ..
            } => (2, outer_cone_angle),
        };

        let light_store_index = if has_slot_store {
            slot_indices
                .as_ref()
                .and_then(|store| store.get_component(entity_id))
                .map(|slot| slot.0)
                .unwrap_or(fallback_counter)
        } else {
            fallback_counter
        };
        if !has_slot_store {
            fallback_counter += 1;
        }

        lights.push(ShadowLightInfo {
            light_type,
            direction: descriptor.direction,
            position: cgmath::Vector3::new(position.0.x, position.0.y, position.0.z),
            caster: caster.clone(),
            outer_cone_angle,
            light_store_index,
        });
    }

    lights
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs::World;
    use ignit_ecs_bridge::LightDescriptor;

    fn point_light() -> LightDescriptor {
        LightDescriptor::new_point(cgmath::Vector3::new(1.0, 1.0, 1.0), 1.0)
    }

    #[test]
    fn collects_light_count_and_shadow_slot() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        let position = cgmath::Vector3::new(1.0, 2.0, 3.0);

        world.attach_component(&entity, point_light()).unwrap();
        world
            .attach_component(&entity, Position::new(position.x, position.y, position.z))
            .unwrap();
        world
            .attach_component(&entity, ShadowCaster::default())
            .unwrap();
        world.attach_component(&entity, LightSlotIndex(7)).unwrap();

        let scene = RenderScene::from_world(&world);

        assert_eq!(scene.light_count, 1);
        assert_eq!(scene.shadow_lights.len(), 1);
        assert_eq!(scene.shadow_lights[0].light_type, 0);
        assert_eq!(scene.shadow_lights[0].light_store_index, 7);
        assert_eq!(scene.shadow_lights[0].position, position);
    }

    #[test]
    fn disabled_shadow_caster_and_missing_position_are_skipped() {
        let mut world = World::new();

        let disabled = world.spawn_entity();
        world.attach_component(&disabled, point_light()).unwrap();
        world
            .attach_component(&disabled, Position::default())
            .unwrap();
        world
            .attach_component(
                &disabled,
                ShadowCaster {
                    enabled: false,
                    ..Default::default()
                },
            )
            .unwrap();

        let missing_position = world.spawn_entity();
        world
            .attach_component(&missing_position, point_light())
            .unwrap();
        world
            .attach_component(&missing_position, ShadowCaster::default())
            .unwrap();

        let scene = RenderScene::from_world(&world);

        assert_eq!(scene.light_count, 2);
        assert!(scene.shadow_lights.is_empty());
    }

    #[test]
    fn collects_only_positional_lights_for_glare() {
        let mut world = World::new();

        let point = world.spawn_entity();
        world.attach_component(&point, point_light()).unwrap();
        world
            .attach_component(&point, Position::new(1.0, 2.0, 3.0))
            .unwrap();

        let directional = world.spawn_entity();
        world
            .attach_component(
                &directional,
                LightDescriptor::new_directional(
                    cgmath::Vector3::new(0.0, -1.0, 0.0),
                    cgmath::Vector3::new(1.0, 1.0, 1.0),
                    1.0,
                ),
            )
            .unwrap();
        world
            .attach_component(&directional, Position::default())
            .unwrap();

        let scene = RenderScene::from_world(&world);

        assert_eq!(scene.glare_lights.len(), 1);
        assert_eq!(
            scene.glare_lights[0].position,
            cgmath::Vector3::new(1.0, 2.0, 3.0)
        );
    }

    #[test]
    fn spot_glare_light_keeps_its_cone_data() {
        let mut world = World::new();
        let spot = world.spawn_entity();
        let direction = cgmath::Vector3::new(0.0, -1.0, 0.0);

        world
            .attach_component(
                &spot,
                LightDescriptor::new_spot(
                    cgmath::Vector3::new(1.0, 0.9, 0.8),
                    30.0,
                    direction,
                    0.1,
                    0.44,
                ),
            )
            .unwrap();
        world
            .attach_component(&spot, Position::new(4.0, 5.0, 6.0))
            .unwrap();

        let scene = RenderScene::from_world(&world);

        assert_eq!(scene.glare_lights.len(), 1);
        let light = &scene.glare_lights[0];
        assert!(light.is_spot);
        assert_eq!(light.direction, direction);
        assert_eq!(light.outer_cone_angle, 0.44);
    }

    #[test]
    fn extracts_and_normalizes_planar_reflectors() {
        let mut world = World::new();
        world.insert_resource(PlanarReflectionSettings {
            enabled: true,
            plane_point: [1.0, 0.0, 2.0],
            plane_normal: [0.0, 2.0, 0.0],
            plane_tolerance: 0.1,
            extra_planes: vec![ignit_ecs_bridge::PlanarReflectionPlane {
                plane_point: [0.0, 5.0, -2.0],
                plane_normal: [0.0, 0.0, 2.0],
                plane_tolerance: 0.2,
            }],
        });

        let planars = RenderScene::from_world(&world).planar_reflections;
        assert_eq!(planars.len(), 2);
        assert_eq!(planars[0].plane_point, cgmath::Vector3::new(1.0, 0.0, 2.0));
        assert!((planars[0].plane_normal.y - 1.0).abs() < 1.0e-6);
        assert!((planars[0].plane_tolerance - 0.1).abs() < 1.0e-6);
        assert_eq!(planars[1].plane_point, cgmath::Vector3::new(0.0, 5.0, -2.0));
        assert!((planars[1].plane_normal.z - 1.0).abs() < 1.0e-6);
        assert!((planars[1].plane_tolerance - 0.2).abs() < 1.0e-6);
    }

    #[test]
    fn disabled_planar_reflector_is_ignored() {
        let mut world = World::new();
        world.insert_resource(PlanarReflectionSettings::default());
        assert!(
            RenderScene::from_world(&world)
                .planar_reflections
                .is_empty()
        );
    }
}
