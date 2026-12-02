//! The 3D physics module and its frame system.

use cgmath::{Point3, Vector3};
use ignit_app::Module;
use ignit_ecs::{Commands, ComponentAccess, System, World};
use ignit_ecs_bridge::{DeltaTime, Position, Rotation};
use ignit_physics::{FixedStep, PhysicsPose3D};
use wgpu::{Device, Queue};

use crate::components::{
    Collider3D, KinematicTarget3D, PhysicsPose3DComponent, RigidBody3D, TeleportRequest3D,
    Velocity3D,
};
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

    pub fn with_gravity(mut self, gravity: Vector3<f32>) -> Self {
        self.gravity = gravity;
        self
    }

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

        vec![Box::new(PhysicsSystem3D::new())]
    }
}

/// Drives one frame of 3D physics: register, prepare, step, writeback.
#[derive(Default)]
pub struct PhysicsSystem3D {
    access: ComponentAccess,
}

impl PhysicsSystem3D {
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<PhysicsWorld3D>()
                .writes::<Position>()
                .writes::<Rotation>()
                .writes::<PhysicsPose3DComponent>(),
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
        let Some(mut physics) = world.get_resource_mut::<PhysicsWorld3D>() else {
            return;
        };
        let physics = &mut *physics;

        register_bodies(world, physics, commands);
        prepare_bodies(world, physics, commands);

        let frame_time = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        let steps = physics.clock_mut().advance(frame_time);
        for _ in 0..steps {
            physics.step();
        }

        writeback_poses(world, physics);
    }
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

fn prepare_bodies(world: &World, physics: &mut PhysicsWorld3D, commands: &mut Commands) {
    let entities: Vec<_> = world.entities().collect();
    let teleports = world.get_component_store::<TeleportRequest3D>();
    let targets = world.get_component_store::<KinematicTarget3D>();
    let velocities = world.get_component_store::<Velocity3D>();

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
        if let Some(velocity) = velocities
            .as_ref()
            .and_then(|store| store.get_component(entity.index))
        {
            physics.set_velocity(*entity, velocity.linear, velocity.angular);
        }
    }
}

fn writeback_poses(world: &World, physics: &PhysicsWorld3D) {
    let alpha = physics.clock().alpha();
    let entities: Vec<_> = world.entities().collect();

    let mut poses = match world.get_component_store_mut::<PhysicsPose3DComponent>() {
        Some(store) => store,
        None => return,
    };
    let mut positions = world.get_component_store_mut::<Position>();
    let mut rotations = world.get_component_store_mut::<Rotation>();

    for entity in entities {
        let Some(pose) = physics.pose(entity) else {
            continue;
        };

        if poses.get_component(entity.index).is_none() {
            poses
                .get_mut_store()
                .attach(entity.index, PhysicsPose3DComponent::new(pose));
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
            *position = Position(render.position);
        }
        if let Some(rotation) = rotations
            .as_mut()
            .and_then(|store| store.get_component_mut(entity.index))
        {
            *rotation = Rotation(render.rotation);
        }
    }
}
