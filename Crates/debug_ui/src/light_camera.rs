//! Debug camera that looks at the scene from a light's point of view.
//!
//! The Rendering panel selects a light entity. While one is selected, the
//! active camera is moved to the light and follows it every frame. The view
//! that was active before the selection is restored when the mode is cleared,
//! when the light is despawned, or when the game switches the active camera.
//!
//! The built-in camera controller is paused while the mode is active so input
//! cannot fight the tracked pose. Its previous enabled state is restored.

use cgmath::{InnerSpace, Matrix3, Point3, Quaternion, Vector3};
use ignit_app::CameraControlSettings;
use ignit_camera::ProjectionMode;
use ignit_ecs::{ComponentAccess, Entity, System, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CameraDirty, LightDescriptor, Position, Rotation,
};
use ignit_light::LightType;

/// Vertical field of view used for point lights, matching one cube-map face.
const POINT_LIGHT_FOV: f32 = std::f32::consts::FRAC_PI_2;
/// Near plane for point/spot light views. Small enough to see nearby geometry.
const LIGHT_CAMERA_NEAR: f32 = 0.05;
/// The spot cone is expanded slightly so its edge is visible instead of being
/// clipped by the viewport, matching the shadow-map projection.
const SPOT_CONE_MARGIN: f32 = 1.02;

/// The view that was active before the light camera took over.
#[derive(Debug, Clone)]
struct SavedView {
    camera: Entity,
    position: Position,
    rotation: Rotation,
    descriptor: CameraDescriptor,
    controller_enabled: bool,
}

/// Runtime state for the light-source camera.
#[derive(Debug, Default)]
pub struct DebugLightCamera {
    light: Option<Entity>,
    saved: Option<SavedView>,
}

/// Lights that can be inspected, as `(entity, label)` pairs sorted by index.
///
/// Only lights with a `Position` are listed; the camera cannot be placed at a
/// light that has no world-space location.
pub fn light_options(world: &World) -> Vec<(Entity, String)> {
    let Some(descriptors) = world.get_component_store::<LightDescriptor>() else {
        return Vec::new();
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return Vec::new();
    };

    let mut options: Vec<(Entity, String)> = descriptors
        .dense
        .iter()
        .filter_map(|&index| {
            let descriptor = descriptors.get_component(index)?;
            positions.get_component(index)?;
            Some((
                Entity::new(index, world.generation(index)),
                format!("{} light #{index}", descriptor.kind_label()),
            ))
        })
        .collect();
    options.sort_by_key(|(entity, _)| entity.index);
    options
}

/// The light currently viewed from, if the mode is active.
pub fn selected_light(world: &World) -> Option<Entity> {
    world
        .get_resource::<DebugLightCamera>()
        .and_then(|state| state.light)
}

/// Activates the light camera for `light`, or restores the previous view when
/// `light` is `None`.
pub fn set_light(world: &mut World, light: Option<Entity>) {
    let previous = selected_light(world);
    if previous == light {
        return;
    }

    let Some(light) = light.filter(|entity| light_pose(world, entity).is_some()) else {
        clear(world);
        return;
    };

    let saved_camera = world
        .get_resource::<DebugLightCamera>()
        .and_then(|state| state.saved.as_ref().map(|saved| saved.camera));
    let already_active = saved_camera.is_some();
    let camera = match saved_camera {
        Some(camera) => camera,
        None => match world.get_resource::<ActiveCamera>().map(|active| active.0) {
            Some(camera) => camera,
            None => return,
        },
    };
    if !world.is_valid(&camera) {
        clear(world);
        return;
    }

    if !already_active {
        let Some(saved) = snapshot(world, camera) else {
            return;
        };
        let controller_enabled = world
            .get_resource::<CameraControlSettings>()
            .map(|settings| settings.enabled)
            .unwrap_or(true);

        let Some(mut state) = world.get_resource_mut::<DebugLightCamera>() else {
            return;
        };
        state.saved = Some(SavedView {
            controller_enabled,
            ..saved
        });
        state.light = Some(light);
        drop(state);

        if controller_enabled
            && let Some(mut settings) = world.get_resource_mut::<CameraControlSettings>()
        {
            settings.enabled = false;
        }
    } else if let Some(mut state) = world.get_resource_mut::<DebugLightCamera>() {
        state.light = Some(light);
    } else {
        return;
    }

    apply_pose(world, light, camera);
}

/// Applies the selected light's pose every frame.
///
/// This runs from the game schedule rather than the UI phase so it wins over
/// hosts that drive their own camera every frame, such as the editor's orbit
/// viewport. It also restores the previous view when the light or the
/// taken-over camera disappears.
pub fn update(world: &World) {
    let active = world.get_resource::<ActiveCamera>().map(|active| active.0);
    let Some((light, camera)) = world.get_resource::<DebugLightCamera>().and_then(|state| {
        state
            .light
            .zip(state.saved.as_ref().map(|saved| saved.camera))
    }) else {
        return;
    };

    if active != Some(camera)
        || !world.is_valid(&camera)
        || !world.is_valid(&light)
        || light_pose(world, &light).is_none()
    {
        clear(world);
        return;
    }

    apply_pose(world, light, camera);
}

/// Restores the saved camera view and clears the selection.
fn clear(world: &World) {
    let saved = world
        .get_resource_mut::<DebugLightCamera>()
        .and_then(|mut state| {
            state.light = None;
            state.saved.take()
        });

    let Some(saved) = saved else {
        return;
    };

    if world.is_valid(&saved.camera) {
        set_position(world, &saved.camera, saved.position.0);
        set_rotation(world, &saved.camera, saved.rotation.0);
        set_descriptor(world, &saved.camera, saved.descriptor);
        mark_camera_dirty(world, &saved.camera);
    }

    // Only undo the pause we applied. If something else enabled the
    // controller while the light camera was active, keep its choice.
    if saved.controller_enabled
        && let Some(mut settings) = world.get_resource_mut::<CameraControlSettings>()
        && !settings.enabled
    {
        settings.enabled = true;
    }
}

fn snapshot(world: &World, camera: Entity) -> Option<SavedView> {
    let position = world
        .get_component_store::<Position>()?
        .get_component(camera.index)
        .copied()?;
    let rotation = world
        .get_component_store::<Rotation>()?
        .get_component(camera.index)
        .copied()?;
    let descriptor = world
        .get_component_store::<CameraDescriptor>()?
        .get_component(camera.index)
        .cloned()?;

    Some(SavedView {
        camera,
        position,
        rotation,
        descriptor,
        controller_enabled: false,
    })
}

/// The light's world position and descriptor, or `None` when the entity no
/// longer carries a light.
fn light_pose(world: &World, light: &Entity) -> Option<(Point3<f32>, LightDescriptor)> {
    if !world.is_valid(light) {
        return None;
    }
    let position = world
        .get_component_store::<Position>()?
        .get_component(light.index)?
        .0;
    let descriptor = world
        .get_component_store::<LightDescriptor>()?
        .get_component(light.index)?
        .clone();
    Some((position, descriptor))
}

fn apply_pose(world: &World, light: Entity, camera: Entity) {
    let Some((light_position, descriptor)) = light_pose(world, &light) else {
        return;
    };
    let Some((saved_position, saved_descriptor)) =
        world.get_resource::<DebugLightCamera>().and_then(|state| {
            state
                .saved
                .as_ref()
                .map(|saved| (saved.position.0, saved.descriptor.clone()))
        })
    else {
        return;
    };

    let direction = normalized_direction(&descriptor);
    let rotation = look_rotation(direction);

    let (position, descriptor) = match &descriptor.light_type {
        LightType::Directional { .. } => {
            // A directional light has no meaningful source position. Keep the
            // view where it was and only align it with the light's direction.
            (saved_position, saved_descriptor)
        }
        LightType::Point { .. } => (
            light_position,
            light_descriptor(saved_descriptor, POINT_LIGHT_FOV, descriptor.range),
        ),
        LightType::Spot {
            outer_cone_angle, ..
        } => {
            let fov = (outer_cone_angle * 2.0 * SPOT_CONE_MARGIN).clamp(0.05, 2.96);
            (
                light_position,
                light_descriptor(saved_descriptor, fov, descriptor.range),
            )
        }
    };

    set_position(world, &camera, position);
    set_rotation(world, &camera, rotation);
    set_descriptor(world, &camera, descriptor);
    mark_camera_dirty(world, &camera);
}

fn light_descriptor(mut descriptor: CameraDescriptor, fov: f32, range: f32) -> CameraDescriptor {
    let far = if range.is_finite() && range > 0.0 {
        range
    } else {
        descriptor.far.max(1.0)
    };
    let near = LIGHT_CAMERA_NEAR.min(far * 0.5).max(0.0001);

    descriptor.projection_mode = ProjectionMode::Perspective;
    descriptor.fovy = cgmath::Rad(fov);
    descriptor.near = near;
    descriptor.far = far.max(near + 0.001);
    descriptor
}

fn normalized_direction(descriptor: &LightDescriptor) -> Vector3<f32> {
    let direction = descriptor.direction;
    if direction.magnitude2() > 1e-12 {
        direction.normalize()
    } else {
        Vector3::new(0.0, -1.0, 0.0)
    }
}

/// Rotation that points the camera's forward axis (`+X`) along `forward`.
///
/// Builds an explicit basis so the horizon stays level instead of applying the
/// smallest possible arc, which would roll the view near the poles.
fn look_rotation(forward: Vector3<f32>) -> Quaternion<f32> {
    let forward = if forward.magnitude2() > 1e-12 {
        forward.normalize()
    } else {
        Vector3::unit_x()
    };
    let up_hint = if forward.y.abs() > 0.99 {
        Vector3::unit_z()
    } else {
        Vector3::unit_y()
    };
    let right = forward.cross(up_hint).normalize();
    let up = right.cross(forward).normalize();

    Matrix3::from_cols(forward, up, right).into()
}

fn set_position(world: &World, entity: &Entity, position: Point3<f32>) {
    if let Some(mut store) = world.get_component_store_mut::<Position>()
        && let Some(index) = store.sparse.get(entity.index).copied().flatten()
    {
        store.components[index] = Position(position);
    }
}

fn set_rotation(world: &World, entity: &Entity, rotation: Quaternion<f32>) {
    if let Some(mut store) = world.get_component_store_mut::<Rotation>()
        && let Some(index) = store.sparse.get(entity.index).copied().flatten()
    {
        store.components[index] = Rotation(rotation);
    }
}

fn set_descriptor(world: &World, entity: &Entity, mut descriptor: CameraDescriptor) {
    // The runtime owns the aspect ratio and updates it on resize. Preserve the
    // live value instead of restoring the activation-time one.
    if let Some(store) = world.get_component_store::<CameraDescriptor>()
        && let Some(current) = store.get_component(entity.index)
    {
        descriptor.aspect = current.aspect;
    }

    if let Some(mut store) = world.get_component_store_mut::<CameraDescriptor>()
        && let Some(index) = store.sparse.get(entity.index).copied().flatten()
    {
        store.components[index] = descriptor;
    }
}

fn mark_camera_dirty(world: &World, entity: &Entity) {
    if let Some(mut store) = world.get_component_store_mut::<CameraDirty>()
        && let Some(index) = store.sparse.get(entity.index).copied().flatten()
    {
        store.components[index] = CameraDirty(true);
    }
}

/// Re-applies the tracked light pose after the rest of the frame has run.
///
/// The debug UI phase runs before game systems, and hosts such as the editor
/// write their orbit camera every frame. Registering this in the game schedule
/// makes the light view the final authority for the active camera.
pub(crate) struct DebugLightCameraSystem {
    access: ComponentAccess,
}

impl DebugLightCameraSystem {
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<LightDescriptor>()
                .writes::<Position>()
                .writes::<Rotation>()
                .writes::<CameraDescriptor>()
                .writes::<CameraDirty>(),
        }
    }
}

impl System for DebugLightCameraSystem {
    fn name(&self) -> &str {
        "debug_light_camera"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut ignit_ecs::Commands) {
        update(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Rad;

    fn camera_world() -> (World, Entity, Entity) {
        let mut world = World::new();
        let camera = world.spawn_bundle((
            CameraDescriptor {
                fovy: Rad(0.6),
                near: 0.2,
                far: 500.0,
                ..CameraDescriptor::default()
            },
            Position(Point3::new(1.0, 2.0, 3.0)),
            Rotation::identity(),
            CameraDirty(false),
        ));
        world.insert_resource(ActiveCamera(camera));
        world.insert_resource(CameraControlSettings::default());
        world.insert_resource(DebugLightCamera::default());

        let light = world.spawn_bundle((
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                10.0,
                Vector3::new(0.0, 0.0, -1.0),
                0.2,
                0.4,
            )
            .with_range(25.0),
            Position(Point3::new(-4.0, 5.0, 6.0)),
        ));

        (world, camera, light)
    }

    fn camera_position(world: &World, camera: Entity) -> Point3<f32> {
        world
            .get_component_store::<Position>()
            .unwrap()
            .get_component(camera.index)
            .unwrap()
            .0
    }

    fn camera_rotation(world: &World, camera: Entity) -> Quaternion<f32> {
        world
            .get_component_store::<Rotation>()
            .unwrap()
            .get_component(camera.index)
            .unwrap()
            .0
    }

    fn camera_descriptor(world: &World, camera: Entity) -> CameraDescriptor {
        world
            .get_component_store::<CameraDescriptor>()
            .unwrap()
            .get_component(camera.index)
            .unwrap()
            .clone()
    }

    fn forward(world: &World, camera: Entity) -> Vector3<f32> {
        Rotation(camera_rotation(world, camera))
            .forward_right_up()
            .0
    }

    #[test]
    fn selecting_a_spot_light_moves_and_orients_the_camera() {
        let (mut world, camera, light) = camera_world();

        set_light(&mut world, Some(light));

        assert_eq!(camera_position(&world, camera), Point3::new(-4.0, 5.0, 6.0));
        let direction = forward(&world, camera);
        assert!(
            direction.dot(Vector3::new(0.0, 0.0, -1.0)) > 0.999,
            "camera must look along the light direction, got {direction:?}"
        );

        let descriptor = camera_descriptor(&world, camera);
        assert!((descriptor.fovy.0 - 0.4 * 2.0 * SPOT_CONE_MARGIN).abs() < 1e-5);
        assert!((descriptor.near - LIGHT_CAMERA_NEAR).abs() < 1e-6);
        assert_eq!(descriptor.far, 25.0);
        assert!(
            !world
                .get_resource::<CameraControlSettings>()
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn selecting_a_point_light_uses_a_ninety_degree_view() {
        let (mut world, camera, _) = camera_world();
        let light = world.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 10.0).with_range(12.0),
            Position(Point3::new(7.0, 8.0, 9.0)),
        ));

        set_light(&mut world, Some(light));

        assert_eq!(camera_position(&world, camera), Point3::new(7.0, 8.0, 9.0));
        let descriptor = camera_descriptor(&world, camera);
        assert!((descriptor.fovy.0 - POINT_LIGHT_FOV).abs() < 1e-6);
        assert_eq!(descriptor.far, 12.0);
    }

    #[test]
    fn directional_lights_keep_the_view_position_and_align_it() {
        let (mut world, camera, _) = camera_world();
        let original = camera_position(&world, camera);
        let original_descriptor = camera_descriptor(&world, camera);
        let light = world.spawn_bundle((
            LightDescriptor::new_directional(
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 1.0, 1.0),
                1.0,
            ),
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));

        set_light(&mut world, Some(light));

        assert_eq!(camera_position(&world, camera), original);
        assert!(forward(&world, camera).dot(Vector3::new(0.0, -1.0, 0.0)) > 0.999);
        let descriptor = camera_descriptor(&world, camera);
        assert_eq!(descriptor.fovy, original_descriptor.fovy);
        assert_eq!(descriptor.far, original_descriptor.far);
        assert_eq!(descriptor.near, original_descriptor.near);
    }

    #[test]
    fn clearing_the_selection_restores_the_previous_view() {
        let (mut world, camera, light) = camera_world();
        let original_position = camera_position(&world, camera);
        let original_rotation = camera_rotation(&world, camera);
        let original_descriptor = camera_descriptor(&world, camera);

        set_light(&mut world, Some(light));
        set_light(&mut world, None);

        assert_eq!(camera_position(&world, camera), original_position);
        assert_eq!(camera_rotation(&world, camera), original_rotation);
        assert_eq!(
            camera_descriptor(&world, camera).fovy,
            original_descriptor.fovy
        );
        assert_eq!(
            camera_descriptor(&world, camera).near,
            original_descriptor.near
        );
        assert!(
            world
                .get_resource::<CameraControlSettings>()
                .unwrap()
                .enabled
        );
        assert_eq!(selected_light(&world), None);
    }

    #[test]
    fn despawned_lights_restore_the_previous_view() {
        let (mut world, camera, light) = camera_world();
        let original_position = camera_position(&world, camera);

        set_light(&mut world, Some(light));
        world.despawn_entity(&light);
        update(&world);

        assert_eq!(camera_position(&world, camera), original_position);
        assert_eq!(selected_light(&world), None);
    }

    #[test]
    fn updates_follow_a_moving_light() {
        let (mut world, camera, light) = camera_world();
        set_light(&mut world, Some(light));

        if let Some(mut store) = world.get_component_store_mut::<Position>()
            && let Some(index) = store.sparse.get(light.index).copied().flatten()
        {
            store.components[index] = Position(Point3::new(11.0, 12.0, 13.0));
        }
        update(&world);

        assert_eq!(
            camera_position(&world, camera),
            Point3::new(11.0, 12.0, 13.0)
        );
    }

    #[test]
    fn tracking_reclaims_the_camera_after_another_system_moves_it() {
        let (mut world, camera, light) = camera_world();
        set_light(&mut world, Some(light));

        // Simulate a host (for example the editor orbit viewport) writing its
        // own pose during the frame.
        set_position(&world, &camera, Point3::new(0.0, 0.0, 0.0));
        set_rotation(&world, &camera, Quaternion::new(1.0, 0.0, 0.0, 0.0));
        update(&world);

        assert_eq!(camera_position(&world, camera), Point3::new(-4.0, 5.0, 6.0));
        assert!(
            forward(&world, camera).dot(Vector3::new(0.0, 0.0, -1.0)) > 0.999,
            "the tracked light pose must win over the host camera"
        );
    }

    #[test]
    fn switching_the_active_camera_clears_the_mode() {
        let (mut world, camera, light) = camera_world();
        set_light(&mut world, Some(light));

        let other = world.spawn_bundle((
            CameraDescriptor::default(),
            Position(Point3::new(20.0, 21.0, 22.0)),
            Rotation::identity(),
        ));
        world.insert_resource(ActiveCamera(other));
        update(&world);

        assert_eq!(selected_light(&world), None);
        assert_eq!(camera_position(&world, camera), Point3::new(1.0, 2.0, 3.0));
        assert!(
            world
                .get_resource::<CameraControlSettings>()
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn switching_lights_keeps_the_original_saved_view() {
        let (mut world, camera, first) = camera_world();
        let original = camera_position(&world, camera);
        let second = world.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 1.0),
            Position(Point3::new(9.0, 8.0, 7.0)),
        ));

        set_light(&mut world, Some(first));
        set_light(&mut world, Some(second));
        assert_eq!(camera_position(&world, camera), Point3::new(9.0, 8.0, 7.0));

        set_light(&mut world, None);
        assert_eq!(camera_position(&world, camera), original);
    }

    #[test]
    fn restoring_keeps_a_controller_that_was_already_disabled() {
        let (mut world, _camera, light) = camera_world();
        world
            .get_resource_mut::<CameraControlSettings>()
            .unwrap()
            .enabled = false;

        set_light(&mut world, Some(light));
        set_light(&mut world, None);

        assert!(
            !world
                .get_resource::<CameraControlSettings>()
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn selecting_an_invalid_light_restores_the_previous_view() {
        let (mut world, camera, light) = camera_world();
        let original_position = camera_position(&world, camera);
        set_light(&mut world, Some(light));

        let other = world.spawn_entity();
        set_light(&mut world, Some(other));

        assert_eq!(camera_position(&world, camera), original_position);
        assert_eq!(selected_light(&world), None);
    }

    #[test]
    fn light_options_are_sorted_and_labelled_by_kind() {
        let (mut world, _camera, light) = camera_world();
        let point = world.spawn_bundle((
            LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 1.0),
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));

        let options = light_options(&world);

        assert_eq!(options.len(), 2);
        assert!(
            options
                .windows(2)
                .all(|pair| pair[0].0.index < pair[1].0.index)
        );
        assert!(
            options
                .iter()
                .any(|(entity, label)| { *entity == light && label.starts_with("Spot light #") })
        );
        assert!(
            options
                .iter()
                .any(|(entity, label)| { *entity == point && label.starts_with("Point light #") })
        );
    }

    #[test]
    fn lights_without_a_position_are_not_offered() {
        let (mut world, _camera, light) = camera_world();
        let orphan = world.spawn_entity();
        world
            .attach_component(
                &orphan,
                LightDescriptor::new_point(Vector3::new(1.0, 1.0, 1.0), 1.0),
            )
            .expect("orphan light");

        let options = light_options(&world);

        assert_eq!(options.len(), 1);
        assert_eq!(options[0].0, light);
        assert!(
            options.iter().all(|(entity, _)| *entity != orphan),
            "a light without Position must not appear in the dropdown"
        );
    }

    #[test]
    fn look_rotation_points_forward_and_keeps_a_level_horizon() {
        for direction in [
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.3, 0.4, -0.5),
            Vector3::new(-0.2, 0.7, 0.6),
        ] {
            let rotation = Rotation(look_rotation(direction));
            let (forward, _, up) = rotation.forward_right_up();
            assert!(
                forward.dot(direction.normalize()) > 0.999,
                "forward {forward:?} does not match {direction:?}"
            );
            assert!(
                up.y >= -0.001,
                "horizon rolled for {direction:?}: up = {up:?}"
            );
        }
    }
}
