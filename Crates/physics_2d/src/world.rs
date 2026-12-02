//! The Rapier 2D world wrapper.
//!
//! All Rapier types stay inside this module. Callers work with
//! [`PhysicsHandle`], [`PhysicsPose2D`], and [`Collider2D`].

use cgmath::{Point2, Vector2};
use hashbrown::HashMap;
use ignit_ecs::Entity;
use ignit_physics::{BodyKind, FixedStep, HandleRegistry, PhysicsHandle, PhysicsPose2D};
use rapier2d::prelude::{
    ColliderBuilder, ColliderHandle, Group, InteractionGroups, InteractionTestMode, PhysicsWorld,
    Pose, RigidBodyBuilder, RigidBodyHandle, Rotation, Vector,
};

use crate::components::{Collider2D, RigidBody2D};

/// Per-body bookkeeping: the Rapier handles behind a [`PhysicsHandle`].
#[derive(Debug, Clone, Copy)]
struct BodyRecord {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
}

/// A 2D physics world: bodies, colliders, gravity, and a fixed-step clock.
///
/// One collider per entity is supported. Re-spawn the entity to change a
/// collider's shape; transforms, velocities, and targets update in place.
pub struct PhysicsWorld2D {
    world: PhysicsWorld,
    clock: FixedStep,
    entities: HandleRegistry<Entity>,
    records: HashMap<PhysicsHandle, BodyRecord>,
    pixels_per_meter: f32,
}

/// Default world scale for 2D: 100 screen pixels per metre.
pub const DEFAULT_PIXELS_PER_METER: f32 = 100.0;

impl Default for PhysicsWorld2D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsWorld2D {
    /// Creates a world with Rapier's default gravity (`-9.81` on +Y).
    pub fn new() -> Self {
        Self {
            world: PhysicsWorld::new(),
            clock: FixedStep::new(60.0),
            entities: HandleRegistry::new(),
            records: HashMap::new(),
            pixels_per_meter: DEFAULT_PIXELS_PER_METER,
        }
    }

    /// Creates a world with a custom gravity vector in metres per second².
    pub fn with_gravity(gravity: Vector2<f32>) -> Self {
        let mut world = Self::new();
        world.set_gravity(gravity);
        world
    }

    pub fn set_gravity(&mut self, gravity: Vector2<f32>) {
        self.world.gravity = Vector::new(gravity.x, gravity.y);
    }

    pub fn gravity(&self) -> Vector2<f32> {
        Vector2::new(self.world.gravity.x, self.world.gravity.y)
    }

    /// The fixed-step clock shared with the render interpolator.
    pub fn clock(&self) -> &FixedStep {
        &self.clock
    }

    pub fn clock_mut(&mut self) -> &mut FixedStep {
        &mut self.clock
    }

    /// Screen pixels per world metre.
    pub fn pixels_per_meter(&self) -> f32 {
        self.pixels_per_meter
    }

    /// Sets the screen pixels per world metre. Values at or below zero are
    /// ignored so the conversion never divides by zero.
    pub fn set_pixels_per_meter(&mut self, pixels_per_meter: f32) {
        if pixels_per_meter > 0.0 && pixels_per_meter.is_finite() {
            self.pixels_per_meter = pixels_per_meter;
        }
    }

    /// Converts metres to screen pixels.
    pub fn to_pixels(&self, metres: Vector2<f32>) -> Vector2<f32> {
        metres * self.pixels_per_meter
    }

    /// Converts screen pixels to metres.
    pub fn to_metres(&self, pixels: Vector2<f32>) -> Vector2<f32> {
        pixels / self.pixels_per_meter
    }

    /// The stable physics handle for `entity`, if it has a body.
    pub fn handle_for(&self, entity: Entity) -> Option<PhysicsHandle> {
        self.entities.handle(&entity)
    }

    /// The entity behind `handle`, if it is still registered.
    pub fn entity_for(&self, handle: PhysicsHandle) -> Option<Entity> {
        self.entities.element(handle)
    }

    pub fn body_count(&self) -> usize {
        self.entities.len()
    }

    /// Registers a body for `entity` at `pose`.
    ///
    /// Returns `None` if the entity already has one.
    pub fn insert_body(
        &mut self,
        entity: Entity,
        body: &RigidBody2D,
        pose: PhysicsPose2D,
    ) -> Option<PhysicsHandle> {
        if self.entities.contains(&entity) {
            return None;
        }

        let builder = match body.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            BodyKind::Static => RigidBodyBuilder::fixed(),
        }
        .translation(Vector::new(pose.position.x, pose.position.y))
        .rotation(pose.rotation)
        .gravity_scale(body.gravity_scale)
        .linear_damping(body.linear_damping)
        .angular_damping(body.angular_damping);

        let handle = self.world.bodies.insert(builder.build());
        let physics_handle = self.entities.insert(entity);
        self.records.insert(
            physics_handle,
            BodyRecord {
                body: handle,
                collider: None,
            },
        );

        Some(physics_handle)
    }

    /// Attaches (or replaces) the collider of `entity`.
    ///
    /// Returns `false` when the entity has no body.
    pub fn attach_collider(&mut self, entity: Entity, collider: &Collider2D) -> bool {
        let Some(physics_handle) = self.entities.handle(&entity) else {
            return false;
        };
        let Some(record) = self.records.get(&physics_handle).copied() else {
            return false;
        };

        if let Some(existing) = record.collider {
            self.world.colliders.remove(
                existing,
                &mut self.world.islands,
                &mut self.world.bodies,
                &mut self.world.soft_bodies,
                false,
            );
        }

        let builder = collider_builder(collider);
        let Some(builder) = builder else {
            return false;
        };

        let handle =
            self.world
                .colliders
                .insert_with_parent(builder, record.body, &mut self.world.bodies);

        if let Some(record) = self.records.get_mut(&physics_handle) {
            record.collider = Some(handle);
        }

        true
    }

    /// Removes the body and collider of `entity`.
    pub fn remove_body(&mut self, entity: Entity) -> bool {
        let Some(physics_handle) = self.entities.remove(&entity) else {
            return false;
        };
        self.release(physics_handle);
        true
    }

    /// Drops every body whose entity no longer exists.
    ///
    /// Returns the removed handles so callers can mirror the cleanup.
    pub fn retain_entities(&mut self, keep: impl FnMut(&Entity) -> bool) -> Vec<PhysicsHandle> {
        let removed = self.entities.retain_handles(keep);
        for handle in &removed {
            self.release(*handle);
        }
        removed
    }

    fn release(&mut self, handle: PhysicsHandle) {
        let Some(record) = self.records.remove(&handle) else {
            return;
        };

        if let Some(collider) = record.collider {
            self.world.colliders.remove(
                collider,
                &mut self.world.islands,
                &mut self.world.bodies,
                &mut self.world.soft_bodies,
                false,
            );
        }
        self.world.bodies.remove(
            record.body,
            &mut self.world.islands,
            &mut self.world.colliders,
            &mut self.world.impulse_joints,
            &mut self.world.multibody_joints,
            &mut self.world.soft_bodies,
            true,
        );
    }

    /// The confirmed pose of `entity`, if it has a body.
    pub fn pose(&self, entity: Entity) -> Option<PhysicsPose2D> {
        let handle = self.handle_for(entity)?;
        let record = self.records.get(&handle)?;
        let body = self.world.bodies.get(record.body)?;

        Some(PhysicsPose2D::new(
            Point2::new(body.translation().x, body.translation().y),
            body.rotation().angle(),
        ))
    }

    /// The current linear and angular velocity of `entity`.
    pub fn velocity(&self, entity: Entity) -> Option<(Vector2<f32>, f32)> {
        let handle = self.handle_for(entity)?;
        let record = self.records.get(&handle)?;
        let body = self.world.bodies.get(record.body)?;

        Some((
            Vector2::new(body.linvel().x, body.linvel().y),
            body.angvel(),
        ))
    }

    /// Teleports `entity` and clears its velocity.
    pub fn teleport(&mut self, entity: Entity, pose: PhysicsPose2D) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        let Some(body) = self.world.bodies.get_mut(record.body) else {
            return false;
        };

        body.set_translation(Vector::new(pose.position.x, pose.position.y), true);
        body.set_rotation(Rotation::new(pose.rotation), true);
        body.set_linvel(Vector::new(0.0, 0.0), true);
        body.set_angvel(0.0, true);
        true
    }

    /// Sets the velocity of `entity`.
    pub fn set_velocity(&mut self, entity: Entity, velocity: Vector2<f32>, angular: f32) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        let Some(body) = self.world.bodies.get_mut(record.body) else {
            return false;
        };

        body.set_linvel(Vector::new(velocity.x, velocity.y), true);
        body.set_angvel(angular, true);
        true
    }

    /// Moves a kinematic body to `pose` for the next step.
    pub fn set_kinematic_target(&mut self, entity: Entity, pose: PhysicsPose2D) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        let Some(body) = self.world.bodies.get_mut(record.body) else {
            return false;
        };
        if !body.is_kinematic() {
            return false;
        }

        body.set_next_kinematic_position(Pose::new(
            Vector::new(pose.position.x, pose.position.y),
            pose.rotation,
        ));
        true
    }

    /// Advances the simulation by exactly one fixed step.
    pub fn step(&mut self) {
        self.world.step();
    }

    /// Advances the simulation, reporting collision and contact events.
    pub fn step_with_events(&mut self, events: &dyn rapier2d::prelude::EventHandler) {
        self.world.step_with_events(&(), events);
    }

    /// Number of bodies currently simulated.
    pub fn len(&self) -> usize {
        self.world.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.world.bodies.is_empty()
    }
}

/// Builds a Rapier collider from the engine-side description.
fn collider_builder(collider: &Collider2D) -> Option<ColliderBuilder> {
    let builder = match &collider.shape {
        ignit_2d::ColliderShape::Cuboid { half_extents } => {
            ColliderBuilder::cuboid(half_extents.x.max(0.0), half_extents.y.max(0.0))
        }
        ignit_2d::ColliderShape::Ball { radius } => ColliderBuilder::ball(radius.max(0.0)),
        ignit_2d::ColliderShape::ConvexPolygon { points } => {
            let points: Vec<Vector> = points
                .iter()
                .map(|point| Vector::new(point.x, point.y))
                .collect();
            ColliderBuilder::convex_hull(&points)?
        }
    };

    let groups = InteractionGroups::new(
        Group::from_bits_truncate(collider.layers.memberships()),
        Group::from_bits_truncate(collider.layers.filters()),
        InteractionTestMode::And,
    );

    Some(
        builder
            .translation(Vector::new(collider.offset.x, collider.offset.y))
            .collision_groups(groups)
            .sensor(collider.sensor)
            .friction(collider.friction.max(0.0))
            .restitution(collider.restitution.clamp(0.0, 1.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_2d::ColliderShape;

    fn ball_world() -> PhysicsWorld2D {
        let mut world = PhysicsWorld2D::new();
        world.set_gravity(Vector2::new(0.0, -10.0));
        world
    }

    fn spawn_ball(world: &mut PhysicsWorld2D, entity: Entity, y: f32) {
        world
            .insert_body(
                entity,
                &RigidBody2D::dynamic(),
                PhysicsPose2D::from_position(Point2::new(0.0, y)),
            )
            .expect("body registration");
        assert!(world.attach_collider(
            entity,
            &Collider2D::new(ColliderShape::Ball { radius: 0.5 })
        ));
    }

    #[test]
    fn a_body_falls_under_gravity() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        spawn_ball(&mut world, entity, 10.0);

        for _ in 0..60 {
            world.step();
        }

        let pose = world.pose(entity).expect("pose");
        assert!(
            pose.position.y < 10.0,
            "body did not fall: {}",
            pose.position.y
        );
    }

    #[test]
    fn a_fixed_body_does_not_fall() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        world
            .insert_body(
                entity,
                &RigidBody2D::fixed(),
                PhysicsPose2D::from_position(Point2::new(0.0, 5.0)),
            )
            .unwrap();

        for _ in 0..60 {
            world.step();
        }

        let pose = world.pose(entity).unwrap();
        assert!((pose.position.y - 5.0).abs() < 1e-4);
    }

    #[test]
    fn registration_is_idempotent_per_entity() {
        let mut world = ball_world();
        let entity = Entity::new(3, 0);
        let pose = PhysicsPose2D::from_position(Point2::new(1.0, 2.0));

        assert!(
            world
                .insert_body(entity, &RigidBody2D::dynamic(), pose)
                .is_some()
        );
        assert!(
            world
                .insert_body(entity, &RigidBody2D::dynamic(), pose)
                .is_none()
        );
        assert_eq!(world.body_count(), 1);
    }

    #[test]
    fn removal_clears_both_maps() {
        let mut world = ball_world();
        let entity = Entity::new(2, 0);
        spawn_ball(&mut world, entity, 1.0);

        assert!(world.remove_body(entity));
        assert_eq!(world.handle_for(entity), None);
        assert_eq!(world.body_count(), 0);
        assert!(world.is_empty());
        assert!(!world.remove_body(entity));
    }

    #[test]
    fn retain_drops_missing_entities() {
        let mut world = ball_world();
        let keep = Entity::new(0, 0);
        let drop = Entity::new(1, 0);
        spawn_ball(&mut world, keep, 1.0);
        spawn_ball(&mut world, drop, 1.0);

        let removed = world.retain_entities(|entity| *entity == keep);
        assert_eq!(removed.len(), 1);
        assert!(world.handle_for(keep).is_some());
        assert!(world.handle_for(drop).is_none());
    }

    #[test]
    fn teleport_moves_and_clears_velocity() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        spawn_ball(&mut world, entity, 0.0);
        world.set_velocity(entity, Vector2::new(5.0, 5.0), 1.0);

        assert!(world.teleport(entity, PhysicsPose2D::from_position(Point2::new(7.0, 8.0))));
        let pose = world.pose(entity).unwrap();
        assert!((pose.position.x - 7.0).abs() < 1e-4);
        assert!((pose.position.y - 8.0).abs() < 1e-4);

        let (linear, angular) = world.velocity(entity).unwrap();
        assert_eq!(linear, Vector2::new(0.0, 0.0));
        assert_eq!(angular, 0.0);
    }

    #[test]
    fn kinematic_targets_only_apply_to_kinematic_bodies() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        world
            .insert_body(
                entity,
                &RigidBody2D::dynamic(),
                PhysicsPose2D::from_position(Point2::new(0.0, 0.0)),
            )
            .unwrap();

        assert!(
            !world
                .set_kinematic_target(entity, PhysicsPose2D::from_position(Point2::new(1.0, 1.0)))
        );
    }

    #[test]
    fn a_kinematic_body_follows_its_target() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        world
            .insert_body(
                entity,
                &RigidBody2D::kinematic(),
                PhysicsPose2D::from_position(Point2::new(0.0, 0.0)),
            )
            .unwrap();
        world.attach_collider(
            entity,
            &Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );

        assert!(
            world.set_kinematic_target(entity, PhysicsPose2D::from_position(Point2::new(4.0, 0.0)))
        );
        world.step();

        let pose = world.pose(entity).unwrap();
        assert!(
            (pose.position.x - 4.0).abs() < 1e-3,
            "got {}",
            pose.position.x
        );
    }

    #[test]
    fn pixels_and_metres_round_trip() {
        let mut world = PhysicsWorld2D::new();
        world.set_pixels_per_meter(64.0);

        assert_eq!(
            world.to_pixels(Vector2::new(1.0, 2.0)),
            Vector2::new(64.0, 128.0)
        );
        assert_eq!(
            world.to_metres(Vector2::new(64.0, 128.0)),
            Vector2::new(1.0, 2.0)
        );

        // Degenerate scales are rejected rather than dividing by zero.
        world.set_pixels_per_meter(0.0);
        assert_eq!(world.pixels_per_meter(), 64.0);
    }

    #[test]
    fn gravity_is_configurable() {
        let world = PhysicsWorld2D::with_gravity(Vector2::new(0.0, 3.0));
        assert_eq!(world.gravity(), Vector2::new(0.0, 3.0));
    }
}
