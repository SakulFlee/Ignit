//! The 3D physics module and its frame system.

use std::time::Instant;

use cgmath::{Point3, Vector3};
use ignit_app::Module;
use ignit_ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit_ecs_bridge::{
    DeltaTime, ModelDirty, ModelInstanceSelector3D, ModelInstances, Position, Rotation,
    TimingsHistoryConfig, TotalTime,
};
use ignit_physics::{
    FixedStep, PhysicsDiagnostics3D, PhysicsMarker3D, PhysicsMarkerShape3D, PhysicsPose3D,
    PhysicsSourceMarkers3D,
};
use wgpu::{Device, Queue};

use crate::components::{
    CharacterController3D, CharacterState3D, Collider3D, ColliderShape3D, JumpRequest3D,
    KinematicTarget3D, PhysicsPose3DComponent, RigidBody3D, TeleportRequest3D, Velocity3D,
};
use crate::events::{CollisionEvent3D, ContactEvent3D};
use crate::world::PhysicsWorld3D;

/// Installs a [`PhysicsWorld3D`] and the system that advances it.
#[derive(Debug, Clone)]
pub struct PhysicsModule3D {
    gravity: Vector3<f32>,
    rate_hz: f32,
}

impl Default for PhysicsModule3D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsModule3D {
    /// Creates a module with Earth gravity and a 60 Hz step.
    pub fn new() -> Self {
        Self {
            gravity: Vector3::new(0.0, -9.81, 0.0),
            rate_hz: 60.0,
        }
    }

    /// Overrides gravity, in metres per second².
    pub fn with_gravity(mut self, gravity: Vector3<f32>) -> Self {
        self.gravity = gravity;
        self
    }

    /// Overrides the fixed simulation rate.
    pub fn with_rate_hz(mut self, rate_hz: f32) -> Self {
        self.rate_hz = rate_hz;
        self
    }
}

impl Module for PhysicsModule3D {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        let mut physics = PhysicsWorld3D::new();
        physics.set_gravity(self.gravity);
        *physics.clock_mut() = FixedStep::new(self.rate_hz);

        ecs.insert_resource(physics);
        ecs.insert_resource(Events::<CollisionEvent3D>::new());
        ecs.insert_resource(Events::<ContactEvent3D>::new());
        ecs.insert_resource(PhysicsDiagnostics3D::default());

        vec![Box::new(PhysicsSystem3D::new())]
    }
}

/// Freezes automatic 3D physics stepping while `true`.
///
/// The editor uses this to pause a running game's 3D physics while its
/// viewport physics toggle is off and resume it when the toggle is enabled.
/// Bodies, colliders, and diagnostics remain registered; the frame system
/// skips stepping. Removing the resource or setting it to `false` resumes
/// normal stepping.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhysicsPaused3D(pub bool);

/// Drives one frame of 3D physics: register, prepare, step, writeback.
#[derive(Default)]
pub struct PhysicsSystem3D {
    access: ComponentAccess,
}

impl PhysicsSystem3D {
    /// Creates the system with its declared component access.
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<PhysicsPaused3D>()
                .writes::<PhysicsWorld3D>()
                .writes::<Position>()
                .writes::<Rotation>()
                .writes::<PhysicsPose3DComponent>()
                .writes::<CharacterState3D>()
                .writes::<ModelInstances>()
                .writes::<ModelDirty>()
                .writes::<PhysicsDiagnostics3D>()
                .writes::<PhysicsSourceMarkers3D>()
                .writes::<Events<CollisionEvent3D>>()
                .writes::<Events<ContactEvent3D>>(),
        }
    }
}

impl System for PhysicsSystem3D {
    fn name(&self) -> &str {
        "sys_physics_3d"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        if world
            .get_resource::<PhysicsPaused3D>()
            .is_some_and(|paused| paused.0)
        {
            return;
        }
        let Some(mut physics) = world.get_resource_mut::<PhysicsWorld3D>() else {
            return;
        };
        let physics = &mut *physics;

        let frame_started = Instant::now();
        physics.begin_frame();

        let phase_started = Instant::now();
        register_bodies(world, physics, commands);
        let register_ms = elapsed_ms(phase_started);

        let phase_started = Instant::now();
        let frame_time = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        let steps = physics.clock_mut().advance(frame_time);
        prepare_bodies(world, physics, commands, steps);
        let prepare_ms = elapsed_ms(phase_started);

        for _ in 0..steps {
            physics.step();
        }

        let phase_started = Instant::now();
        let (collision_events, contact_events) = publish_events(world, physics);
        let events_ms = elapsed_ms(phase_started);

        let phase_started = Instant::now();
        let (written, skipped) = writeback_poses(world, physics);
        writeback_characters(world, physics);
        let writeback_ms = elapsed_ms(phase_started);

        publish_source_markers(world, physics);

        let mut snapshot = physics.diagnostics();
        snapshot.frame_ms = elapsed_ms(frame_started);
        snapshot.register_ms = register_ms;
        snapshot.prepare_ms = prepare_ms;
        snapshot.writeback_ms = writeback_ms;
        snapshot.events_ms = events_ms;
        snapshot.writebacks = written;
        snapshot.skipped_writebacks = skipped;
        snapshot.collision_events = collision_events;
        snapshot.contact_events = contact_events;

        let elapsed = world.get_resource::<TotalTime>().map_or(0.0, |time| time.0);
        let window_secs = world
            .get_resource::<TimingsHistoryConfig>()
            .and_then(|config| config.enabled.then_some(config.window_secs));
        if let Some(mut diagnostics) = world.get_resource_mut::<PhysicsDiagnostics3D>() {
            diagnostics.last = snapshot;
            diagnostics.history.record(&snapshot, elapsed, window_secs);
        }
    }
}

/// Mirrors the current colliders into the optional editor marker resource.
fn publish_source_markers(world: &World, physics: &PhysicsWorld3D) {
    if world.get_resource::<PhysicsSourceMarkers3D>().is_none() {
        return;
    }
    let markers = physics
        .debug_colliders()
        .into_iter()
        .map(|collider| PhysicsMarker3D {
            pose: collider.pose,
            shape: match collider.shape {
                ColliderShape3D::Cuboid { half_extents } => {
                    PhysicsMarkerShape3D::Cuboid { half_extents }
                }
                ColliderShape3D::Ball { radius } => PhysicsMarkerShape3D::Ball { radius },
                ColliderShape3D::Capsule {
                    half_height,
                    radius,
                } => PhysicsMarkerShape3D::Capsule {
                    half_height,
                    radius,
                },
                ColliderShape3D::ConvexPolygon { points } => {
                    PhysicsMarkerShape3D::ConvexPolygon { points }
                }
            },
            kind: collider.kind,
            sensor: collider.sensor,
            sleeping: collider.sleeping,
        })
        .collect();
    if let Some(mut resource) = world.get_resource_mut::<PhysicsSourceMarkers3D>() {
        resource.0 = markers;
    }
}

/// Returns the collision and contact event counts that were published.
fn publish_events(world: &World, physics: &PhysicsWorld3D) -> (usize, usize) {
    let collisions = physics.drain_collision_events();
    let contacts = physics.drain_contact_events();
    let collision_count = collisions.len();
    let contact_count = contacts.len();

    if let Some(mut events) = world.get_resource_mut::<Events<CollisionEvent3D>>() {
        events.clear();
        for event in collisions {
            events.send(event);
        }
    }

    if let Some(mut events) = world.get_resource_mut::<Events<ContactEvent3D>>() {
        events.clear();
        for event in contacts {
            events.send(event);
        }
    }

    (collision_count, contact_count)
}

fn elapsed_ms(started: Instant) -> f32 {
    started.elapsed().as_secs_f32() * 1000.0
}

fn register_bodies(world: &World, physics: &mut PhysicsWorld3D, commands: &mut Commands) {
    physics.retain_entities(|entity| world.is_valid(entity));

    let entities: Vec<_> = world.entities().collect();
    let bodies = world.get_component_store::<RigidBody3D>();
    let positions = world.get_component_store::<Position>();
    let rotations = world.get_component_store::<Rotation>();
    let colliders = world.get_component_store::<Collider3D>();

    let Some(bodies) = bodies else {
        return;
    };

    for entity in entities {
        if physics.handle_for(entity).is_some() {
            continue;
        }

        let Some(body) = bodies.get_component(entity.index) else {
            continue;
        };

        let position = positions
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map(|position| position.0)
            .unwrap_or_else(|| Point3::new(0.0, 0.0, 0.0));
        let rotation = rotations
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map(|rotation| rotation.0)
            .unwrap_or_else(|| cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0));

        let pose = PhysicsPose3D::new(position, rotation);
        if physics.insert_body(entity, body, pose).is_none() {
            continue;
        }

        commands.attach_component(&entity, PhysicsPose3DComponent::new(pose));

        if let Some(collider) = colliders
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.attach_collider(entity, collider);
        }
    }
}

fn prepare_bodies(
    world: &World,
    physics: &mut PhysicsWorld3D,
    commands: &mut Commands,
    steps: u32,
) {
    let entities: Vec<_> = world.entities().collect();
    let teleports = world.get_component_store::<TeleportRequest3D>();
    let targets = world.get_component_store::<KinematicTarget3D>();
    let velocities = world.get_component_store::<Velocity3D>();

    prepare_characters(world, physics, commands, &entities, steps);

    for entity in &entities {
        if let Some(request) = teleports
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.teleport(*entity, request.pose);
            commands.detach_component::<TeleportRequest3D>(entity);
        }

        if let Some(target) = targets
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.set_kinematic_target(*entity, target.pose);
        }
    }

    for entity in &entities {
        if physics.is_character(*entity) {
            continue;
        }

        if let Some(velocity) = velocities
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.set_velocity(*entity, velocity.linear, velocity.angular);
        }
    }
}

fn prepare_characters(
    world: &World,
    physics: &mut PhysicsWorld3D,
    commands: &mut Commands,
    entities: &[Entity],
    steps: u32,
) {
    let controllers = world.get_component_store::<CharacterController3D>();
    let states = world.get_component_store::<CharacterState3D>();
    let jumps = world.get_component_store::<JumpRequest3D>();

    let mut active = Vec::new();
    for entity in entities {
        let Some(config) = controllers
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        else {
            continue;
        };

        if !physics.set_character_controller(*entity, *config) {
            continue;
        }
        active.push(*entity);

        if states
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .is_none()
        {
            commands.attach_component(entity, CharacterState3D::default());
        }
    }

    for entity in physics.character_entities().collect::<Vec<_>>() {
        if active.contains(&entity) {
            continue;
        }
        physics.clear_character_controller(entity);
        commands.detach_component::<CharacterState3D>(&entity);
    }

    if steps == 0 {
        return;
    }

    for entity in entities {
        if jumps
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .is_some()
        {
            physics.request_jump(*entity);
            commands.detach_component::<JumpRequest3D>(entity);
        }
    }
}

fn writeback_characters(world: &World, physics: &PhysicsWorld3D) {
    let entities: Vec<_> = world.entities().collect();
    let Some(mut states) = world.get_component_store_mut::<CharacterState3D>() else {
        return;
    };

    for entity in entities {
        let Some(state) = physics.character_state(entity) else {
            continue;
        };

        if let Some(current) = states.get_component_mut(entity.index) {
            *current = state;
        } else {
            states.get_mut_store().attach(entity.index, state);
        }
    }
}

/// Writes confirmed poses into ECS and returns `(written, skipped)`.
///
/// A body whose pose did not change is skipped entirely, so a sleeping stack
/// does not rewrite `Position`, `Rotation`, or `ModelInstances` every frame.
fn writeback_poses(world: &World, physics: &PhysicsWorld3D) -> (usize, usize) {
    let alpha = physics.clock().alpha();
    let entities: Vec<_> = world.entities().collect();
    let mut written = 0;
    let mut skipped = 0;

    let mut poses = match world.get_component_store_mut::<PhysicsPose3DComponent>() {
        Some(store) => store,
        None => return (0, 0),
    };
    let mut positions = world.get_component_store_mut::<Position>();
    let mut rotations = world.get_component_store_mut::<Rotation>();
    let mut instances = world.get_component_store_mut::<ModelInstances>();
    let selectors = world.get_component_store::<ModelInstanceSelector3D>();
    let mut dirty = world.get_component_store_mut::<ModelDirty>();

    for entity in entities {
        let Some(pose) = physics.pose(entity) else {
            continue;
        };

        let mut changed = false;
        if poses.get_component(entity.index).is_none() {
            poses
                .get_mut_store()
                .attach(entity.index, PhysicsPose3DComponent::new(pose));
            changed = true;
        }

        let Some(history) = poses.get_component_mut(entity.index) else {
            continue;
        };
        if history.0.current() != pose {
            history.0.push(pose);
        }
        let render = history.0.interpolated(alpha);

        if let Some(position) = positions
            .as_mut()
            .and_then(|store| store.get_component_mut(entity.index))
        {
            let next = Position(render.position);
            if *position != next {
                *position = next;
                changed = true;
            }
        }
        if let Some(rotation) = rotations
            .as_mut()
            .and_then(|store| store.get_component_mut(entity.index))
        {
            let next = Rotation(render.rotation);
            if *rotation != next {
                *rotation = next;
                changed = true;
            }
        }

        // Model entities render from ModelInstances, not Position/Rotation.
        // Write the selected instance (lowest ULID by default) and only mark
        // the model dirty when the pose actually changed.
        if let Some(instance_store) = instances.as_mut()
            && let Some(model_instances) = instance_store.get_component_mut(entity.index)
        {
            let selected = selectors
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .and_then(|selector| selector.0);
            let key = selected
                .filter(|key| model_instances.0.contains_key(key))
                .or_else(|| model_instances.0.keys().min().copied());

            if let Some(key) = key
                && let Some(transform) = model_instances.0.get_mut(&key)
            {
                let instance_changed = transform.position
                    != Vector3::new(render.position.x, render.position.y, render.position.z)
                    || transform.rotation != render.rotation;

                if instance_changed {
                    changed = true;
                    transform.position =
                        Vector3::new(render.position.x, render.position.y, render.position.z);
                    transform.rotation = render.rotation;

                    if let Some(store) = dirty.as_mut() {
                        match store.get_component_mut(entity.index) {
                            Some(flag) => flag.0 = true,
                            None => {
                                store.get_mut_store().attach(entity.index, ModelDirty(true));
                            }
                        }
                    }
                }
            }
        }

        if changed {
            written += 1;
        } else {
            skipped += 1;
        }
    }

    (written, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Quaternion;

    #[test]
    fn paused_resource_skips_physics_stepping() {
        let mut world = World::new();
        world.insert_resource(PhysicsWorld3D::new());
        world.insert_resource(DeltaTime(1.0 / 60.0));
        let body = world.spawn_bundle((
            RigidBody3D::dynamic(),
            Collider3D::new(ColliderShape3D::ball(0.5)),
            Position(Point3::new(0.0, 5.0, 0.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        world.insert_resource(PhysicsPaused3D(true));
        let mut system = PhysicsSystem3D::new();
        for _ in 0..5 {
            let mut commands = Commands::new();
            system.run(&world, &mut commands);
            commands.flush(&mut world).unwrap();
        }
        let paused_y = world
            .get_component_store::<Position>()
            .and_then(|store| store.get_component(body.index).copied())
            .expect("body position")
            .0
            .y;
        assert_eq!(paused_y, 5.0);

        world.insert_resource(PhysicsPaused3D(false));
        for _ in 0..20 {
            let mut commands = Commands::new();
            system.run(&world, &mut commands);
            commands.flush(&mut world).unwrap();
        }
        let resumed_y = world
            .get_component_store::<Position>()
            .and_then(|store| store.get_component(body.index).copied())
            .expect("body position")
            .0
            .y;
        assert!(
            resumed_y < 4.9,
            "body did not fall after unpausing: {resumed_y}"
        );
    }
}
