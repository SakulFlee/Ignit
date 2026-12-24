//! The 2D physics module and its frame system.

use std::time::Instant;

use cgmath::{Point2, Vector2};
use ignit_app::Module;
use ignit_ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit_ecs_bridge::{DeltaTime, Shape2D, TimingsHistoryConfig, TotalTime, Transform2D};
use ignit_physics::{FixedStep, PhysicsDiagnostics2D, PhysicsPose2D};
use wgpu::{Device, Queue};

use crate::components::{
    CharacterController2D, CharacterState2D, Collider2D, JumpRequest2D, KinematicTarget2D,
    PhysicsPose2DComponent, RigidBody2D, TeleportRequest2D, Velocity2D,
};
use crate::events::{CollisionEvent2D, ContactEvent2D};
use crate::world::PhysicsWorld2D;

/// Installs a [`PhysicsWorld2D`] and the system that advances it.
///
/// The module bootstraps nothing until it is registered, so a game that only
/// needs 3D physics never builds the 2D backend.
#[derive(Debug, Clone)]
pub struct PhysicsModule2D {
    pub(crate) gravity: Vector2<f32>,
    pub(crate) rate_hz: f32,
    pub(crate) pixels_per_meter: f32,
}

impl Default for PhysicsModule2D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsModule2D {
    /// Creates a module with Earth gravity and a 60 Hz step.
    pub fn new() -> Self {
        Self {
            gravity: Vector2::new(0.0, -9.81),
            rate_hz: 60.0,
            pixels_per_meter: crate::world::DEFAULT_PIXELS_PER_METER,
        }
    }

    /// Overrides gravity, in metres per second².
    pub fn with_gravity(mut self, gravity: Vector2<f32>) -> Self {
        self.gravity = gravity;
        self
    }

    /// Overrides the fixed simulation rate.
    pub fn with_rate_hz(mut self, rate_hz: f32) -> Self {
        self.rate_hz = rate_hz;
        self
    }

    /// Overrides the screen pixels per world metre.
    pub fn with_pixels_per_meter(mut self, pixels_per_meter: f32) -> Self {
        self.pixels_per_meter = pixels_per_meter;
        self
    }
}

impl Module for PhysicsModule2D {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        let mut physics = PhysicsWorld2D::new();
        physics.set_gravity(self.gravity);
        physics.set_pixels_per_meter(self.pixels_per_meter);
        *physics.clock_mut() = FixedStep::new(self.rate_hz);

        ecs.insert_resource(physics);
        ecs.insert_resource(Events::<CollisionEvent2D>::new());
        ecs.insert_resource(Events::<ContactEvent2D>::new());
        ecs.insert_resource(PhysicsDiagnostics2D::default());

        vec![Box::new(PhysicsSystem2D::new())]
    }
}

/// Drives one frame of 2D physics.
///
/// The phases always run in order — register, prepare, step, writeback — inside
/// a single system, so there are no cross-set ordering hazards to configure.
#[derive(Default)]
pub struct PhysicsSystem2D {
    access: ComponentAccess,
}

impl PhysicsSystem2D {
    /// Creates the system with its declared component access.
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<PhysicsWorld2D>()
                .writes::<Transform2D>()
                .writes::<PhysicsPose2DComponent>()
                .writes::<CharacterState2D>()
                .writes::<Events<CollisionEvent2D>>()
                .writes::<Events<ContactEvent2D>>()
                .writes::<PhysicsDiagnostics2D>(),
        }
    }
}

impl System for PhysicsSystem2D {
    fn name(&self) -> &str {
        "sys_physics_2d"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let Some(mut physics) = world.get_resource_mut::<PhysicsWorld2D>() else {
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
        if let Some(mut diagnostics) = world.get_resource_mut::<PhysicsDiagnostics2D>() {
            diagnostics.last = snapshot;
            diagnostics.history.record(&snapshot, elapsed, window_secs);
        }
    }
}

fn elapsed_ms(started: Instant) -> f32 {
    started.elapsed().as_secs_f32() * 1000.0
}

/// Publishes the frame's collision and contact events into the ECS queues.
///
/// The queues are cleared first, so consumers see exactly the events emitted by
/// the physics work of the current frame. Draining the backend here also means
/// a substep-heavy frame reports all of its steps at once.
///
/// Returns the collision and contact event counts that were published.
fn publish_events(world: &World, physics: &PhysicsWorld2D) -> (usize, usize) {
    let collisions = physics.drain_collision_events();
    let contacts = physics.drain_contact_events();
    let collision_count = collisions.len();
    let contact_count = contacts.len();

    if let Some(mut events) = world.get_resource_mut::<Events<CollisionEvent2D>>() {
        events.clear();
        for event in collisions {
            events.send(event);
        }
    }

    if let Some(mut events) = world.get_resource_mut::<Events<ContactEvent2D>>() {
        events.clear();
        for event in contacts {
            events.send(event);
        }
    }

    (collision_count, contact_count)
}

/// Ensures every entity with a [`RigidBody2D`] has a backend body and collider.
fn register_bodies(world: &World, physics: &mut PhysicsWorld2D, commands: &mut Commands) {
    // Despawned entities must not leave stale bodies behind.
    physics.retain_entities(|entity| world.is_valid(entity));

    let entities: Vec<_> = world.entities().collect();
    let bodies = world.get_component_store::<RigidBody2D>();
    let transforms = world.get_component_store::<Transform2D>();
    let colliders = world.get_component_store::<Collider2D>();
    let shapes = world.get_component_store::<Shape2D>();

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

        let pose = transforms
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .map(|transform| {
                PhysicsPose2D::new(
                    Point2::new(transform.position.x, transform.position.y),
                    transform.rotation,
                )
            })
            .unwrap_or_default();

        if physics.insert_body(entity, body, pose).is_none() {
            continue;
        }

        // The pose store is created on the first attach. Queueing it here means
        // writeback can find the store from the next frame onwards.
        commands.attach_component(&entity, PhysicsPose2DComponent::new(pose));

        let collider = colliders
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
            .cloned()
            .or_else(|| {
                shapes
                    .as_ref()
                    .and_then(|store| store.get_component(entity.index))
                    .map(Collider2D::from_shape)
            });

        if let Some(collider) = collider {
            physics.attach_collider(entity, &collider);
        }
    }
}

/// Applies gameplay intent: characters, teleports, kinematic targets, and
/// velocities.
fn prepare_bodies(
    world: &World,
    physics: &mut PhysicsWorld2D,
    commands: &mut Commands,
    steps: u32,
) {
    let entities: Vec<_> = world.entities().collect();
    let teleports = world.get_component_store::<TeleportRequest2D>();
    let targets = world.get_component_store::<KinematicTarget2D>();
    let velocities = world.get_component_store::<Velocity2D>();

    prepare_characters(world, physics, commands, &entities, steps);

    for entity in &entities {
        if let Some(request) = teleports
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.teleport(*entity, request.pose);
            // Consume the request so the next frame cannot replay it.
            commands.detach_component::<TeleportRequest2D>(entity);
        }

        if let Some(target) = targets
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.set_kinematic_target(*entity, target.pose);
        }
    }

    for entity in &entities {
        // Characters own their own motion; setting a linear velocity on a
        // kinematic body would be ignored and is misleading.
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

/// Registers character controllers and their per-frame intent.
fn prepare_characters(
    world: &World,
    physics: &mut PhysicsWorld2D,
    commands: &mut Commands,
    entities: &[Entity],
    steps: u32,
) {
    let controllers = world.get_component_store::<CharacterController2D>();
    let states = world.get_component_store::<CharacterState2D>();
    let jumps = world.get_component_store::<JumpRequest2D>();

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
            commands.attach_component(entity, CharacterState2D::default());
        }
    }

    // A removed controller stops moving and drops its published state.
    for entity in physics.character_entities().collect::<Vec<_>>() {
        if active.contains(&entity) {
            continue;
        }
        physics.clear_character_controller(entity);
        commands.detach_component::<CharacterState2D>(&entity);
    }

    // A jump request only makes sense if a step consumes it this frame;
    // otherwise it stays attached for the next one.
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
            commands.detach_component::<JumpRequest2D>(entity);
        }
    }
}

/// Publishes the result of the last character step.
fn writeback_characters(world: &World, physics: &PhysicsWorld2D) {
    let entities: Vec<_> = world.entities().collect();
    let Some(mut states) = world.get_component_store_mut::<CharacterState2D>() else {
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

/// Pushes confirmed poses into the ECS and writes the interpolated render pose.
///
/// Returns `(written, skipped)`. A transform that already matches the
/// interpolated pose is skipped, so a sleeping stack does not rewrite
/// `Transform2D` every frame.
fn writeback_poses(world: &World, physics: &PhysicsWorld2D) -> (usize, usize) {
    let alpha = physics.clock().alpha();
    let entities: Vec<_> = world.entities().collect();
    let mut written = 0;
    let mut skipped = 0;

    let mut poses = match world.get_component_store_mut::<PhysicsPose2DComponent>() {
        Some(store) => store,
        None => return (0, 0),
    };
    let mut transforms = world.get_component_store_mut::<Transform2D>();

    for entity in entities {
        let Some(pose) = physics.pose(entity) else {
            continue;
        };

        if poses.get_component(entity.index).is_none() {
            poses
                .get_mut_store()
                .attach(entity.index, PhysicsPose2DComponent::new(pose));
        }

        let Some(history) = poses.get_component_mut(entity.index) else {
            continue;
        };
        if history.0.current() != pose {
            history.0.push(pose);
        }
        let render = history.0.interpolated(alpha);

        let mut changed = false;
        if let Some(transform) = transforms
            .as_mut()
            .and_then(|store| store.get_component_mut(entity.index))
        {
            let position = Vector2::new(render.position.x, render.position.y);
            if transform.position != position || transform.rotation != render.rotation {
                transform.position = position;
                transform.rotation = render.rotation;
                changed = true;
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
