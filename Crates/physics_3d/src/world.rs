//! The Rapier 3D world wrapper.
//!
//! All Rapier types stay inside this module. Callers work with
//! [`PhysicsHandle`], [`PhysicsPose3D`], and [`Collider3D`].

use cgmath::{Point3, Quaternion, Vector3};
use hashbrown::HashMap;
use ignit_ecs::Entity;
use ignit_physics::{BodyKind, FixedStep, HandleRegistry, PhysicsHandle, PhysicsPose3D};
use rapier3d::prelude::{
    ColliderBuilder, ColliderHandle, Group, InteractionGroups, InteractionTestMode, PhysicsWorld,
    Pose, RigidBodyBuilder, RigidBodyHandle, Rotation, Vector,
};

use crate::components::{Collider3D, CombineRule3D, RigidBody3D};

#[derive(Debug, Clone, Copy)]
struct BodyRecord {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
}

/// A 3D physics world: bodies, colliders, gravity, and a fixed-step clock.
///
/// One collider per entity is supported. Re-spawn the entity to change a
/// collider's shape; transforms, velocities, and targets update in place.
pub struct PhysicsWorld3D {
    world: PhysicsWorld,
    clock: FixedStep,
    entities: HandleRegistry<Entity>,
    records: HashMap<PhysicsHandle, BodyRecord>,
}

impl Default for PhysicsWorld3D {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsWorld3D {
    /// Creates a world with Rapier's default gravity (`-9.81` on +Y).
    pub fn new() -> Self {
        Self {
            world: PhysicsWorld::new(),
            clock: FixedStep::new(60.0),
            entities: HandleRegistry::new(),
            records: HashMap::new(),
        }
    }

    pub fn with_gravity(gravity: Vector3<f32>) -> Self {
        let mut world = Self::new();
        world.set_gravity(gravity);
        world
    }

    pub fn set_gravity(&mut self, gravity: Vector3<f32>) {
        self.world.gravity = Vector::new(gravity.x, gravity.y, gravity.z);
    }

    pub fn gravity(&self) -> Vector3<f32> {
        Vector3::new(
            self.world.gravity.x,
            self.world.gravity.y,
            self.world.gravity.z,
        )
    }

    pub fn clock(&self) -> &FixedStep {
        &self.clock
    }

    pub fn clock_mut(&mut self) -> &mut FixedStep {
        &mut self.clock
    }

    pub fn handle_for(&self, entity: Entity) -> Option<PhysicsHandle> {
        self.entities.handle(&entity)
    }

    pub fn entity_for(&self, handle: PhysicsHandle) -> Option<Entity> {
        self.entities.element(handle)
    }

    pub fn body_count(&self) -> usize {
        self.entities.len()
    }

    pub fn insert_body(
        &mut self,
        entity: Entity,
        body: &RigidBody3D,
        pose: PhysicsPose3D,
    ) -> Option<PhysicsHandle> {
        if self.entities.contains(&entity) {
            return None;
        }

        let builder = match body.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            BodyKind::Static => RigidBodyBuilder::fixed(),
        }
        .pose(Pose::from_parts(
            Vector::new(pose.position.x, pose.position.y, pose.position.z),
            to_rapier_rotation(pose.rotation),
        ))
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

    pub fn attach_collider(&mut self, entity: Entity, collider: &Collider3D) -> bool {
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

        let Some(builder) = collider_builder(collider) else {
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

    pub fn remove_body(&mut self, entity: Entity) -> bool {
        let Some(physics_handle) = self.entities.remove(&entity) else {
            return false;
        };
        self.release(physics_handle);
        true
    }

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

    pub fn pose(&self, entity: Entity) -> Option<PhysicsPose3D> {
        let handle = self.handle_for(entity)?;
        let record = self.records.get(&handle)?;
        let body = self.world.bodies.get(record.body)?;
        let translation = body.translation();
        let rotation = body.rotation();

        Some(PhysicsPose3D::new(
            Point3::new(translation.x, translation.y, translation.z),
            from_rapier_rotation(*rotation),
        ))
    }

    pub fn velocity(&self, entity: Entity) -> Option<(Vector3<f32>, Vector3<f32>)> {
        let handle = self.handle_for(entity)?;
        let record = self.records.get(&handle)?;
        let body = self.world.bodies.get(record.body)?;

        Some((
            Vector3::new(body.linvel().x, body.linvel().y, body.linvel().z),
            Vector3::new(body.angvel().x, body.angvel().y, body.angvel().z),
        ))
    }

    pub fn teleport(&mut self, entity: Entity, pose: PhysicsPose3D) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        let Some(body) = self.world.bodies.get_mut(record.body) else {
            return false;
        };

        body.set_translation(
            Vector::new(pose.position.x, pose.position.y, pose.position.z),
            true,
        );
        body.set_rotation(to_rapier_rotation(pose.rotation), true);
        body.set_linvel(Vector::new(0.0, 0.0, 0.0), true);
        body.set_angvel(Vector::new(0.0, 0.0, 0.0), true);
        true
    }

    pub fn set_velocity(
        &mut self,
        entity: Entity,
        velocity: Vector3<f32>,
        angular: Vector3<f32>,
    ) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        let Some(body) = self.world.bodies.get_mut(record.body) else {
            return false;
        };

        body.set_linvel(Vector::new(velocity.x, velocity.y, velocity.z), true);
        body.set_angvel(Vector::new(angular.x, angular.y, angular.z), true);
        true
    }

    pub fn set_kinematic_target(&mut self, entity: Entity, pose: PhysicsPose3D) -> bool {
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

        body.set_next_kinematic_position(Pose::from_parts(
            Vector::new(pose.position.x, pose.position.y, pose.position.z),
            to_rapier_rotation(pose.rotation),
        ));
        true
    }

    pub fn step(&mut self) {
        self.world.step();
    }

    pub fn step_with_events(&mut self, events: &dyn rapier3d::prelude::EventHandler) {
        self.world.step_with_events(&(), events);
    }

    pub fn len(&self) -> usize {
        self.world.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.world.bodies.is_empty()
    }
}

fn to_rapier_rotation(rotation: Quaternion<f32>) -> Rotation {
    Rotation::from_xyzw(rotation.v.x, rotation.v.y, rotation.v.z, rotation.s)
}

fn from_rapier_rotation(rotation: Rotation) -> Quaternion<f32> {
    Quaternion::new(rotation.w, rotation.x, rotation.y, rotation.z)
}

fn collider_builder(collider: &Collider3D) -> Option<ColliderBuilder> {
    let builder = match &collider.shape {
        crate::components::ColliderShape3D::Cuboid { half_extents } => ColliderBuilder::cuboid(
            half_extents.x.max(0.0),
            half_extents.y.max(0.0),
            half_extents.z.max(0.0),
        ),
        crate::components::ColliderShape3D::Ball { radius } => {
            ColliderBuilder::ball(radius.max(0.0))
        }
        crate::components::ColliderShape3D::Capsule {
            half_height,
            radius,
        } => ColliderBuilder::capsule_y(half_height.max(0.0), radius.max(0.0)),
        crate::components::ColliderShape3D::ConvexPolygon { points } => {
            let points: Vec<Vector> = points
                .iter()
                .map(|point| Vector::new(point.x, point.y, point.z))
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
            .translation(Vector::new(
                collider.offset.x,
                collider.offset.y,
                collider.offset.z,
            ))
            .collision_groups(groups)
            .sensor(collider.sensor)
            .friction(collider.friction.max(0.0))
            .restitution(collider.restitution.clamp(0.0, 1.0))
            .density(collider.density.max(0.0))
            .friction_combine_rule(combine_rule(collider.friction_combine))
            .restitution_combine_rule(combine_rule(collider.restitution_combine)),
    )
}

fn combine_rule(rule: CombineRule3D) -> rapier3d::prelude::CoefficientCombineRule {
    use rapier3d::prelude::CoefficientCombineRule;
    match rule {
        CombineRule3D::Average => CoefficientCombineRule::Average,
        CombineRule3D::Min => CoefficientCombineRule::Min,
        CombineRule3D::Multiply => CoefficientCombineRule::Multiply,
        CombineRule3D::Max => CoefficientCombineRule::Max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::ColliderShape3D;

    fn world_with_gravity() -> PhysicsWorld3D {
        PhysicsWorld3D::with_gravity(Vector3::new(0.0, -10.0, 0.0))
    }

    fn spawn_ball(world: &mut PhysicsWorld3D, entity: Entity, y: f32) {
        world
            .insert_body(
                entity,
                &RigidBody3D::dynamic(),
                PhysicsPose3D::from_position(Point3::new(0.0, y, 0.0)),
            )
            .expect("body registration");
        assert!(world.attach_collider(entity, &Collider3D::new(ColliderShape3D::ball(0.5))));
    }

    #[test]
    fn a_body_falls_under_gravity() {
        let mut world = world_with_gravity();
        let entity = Entity::new(0, 0);
        spawn_ball(&mut world, entity, 10.0);

        for _ in 0..60 {
            world.step();
        }

        assert!(world.pose(entity).unwrap().position.y < 10.0);
    }

    #[test]
    fn fixed_bodies_stay_put() {
        let mut world = world_with_gravity();
        let entity = Entity::new(0, 0);
        world
            .insert_body(
                entity,
                &RigidBody3D::fixed(),
                PhysicsPose3D::from_position(Point3::new(0.0, 5.0, 0.0)),
            )
            .unwrap();

        for _ in 0..30 {
            world.step();
        }

        assert!((world.pose(entity).unwrap().position.y - 5.0).abs() < 1e-4);
    }

    #[test]
    fn teleport_round_trips_a_pose() {
        let mut world = world_with_gravity();
        let entity = Entity::new(0, 0);
        spawn_ball(&mut world, entity, 0.0);

        let target = PhysicsPose3D::new(
            Point3::new(1.0, 2.0, 3.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
        );
        assert!(world.teleport(entity, target));

        let pose = world.pose(entity).unwrap();
        assert!((pose.position.x - 1.0).abs() < 1e-4);
        assert!((pose.position.z - 3.0).abs() < 1e-4);
    }

    #[test]
    fn removal_releases_both_handles() {
        let mut world = world_with_gravity();
        let entity = Entity::new(1, 0);
        spawn_ball(&mut world, entity, 1.0);

        assert!(world.remove_body(entity));
        assert!(world.handle_for(entity).is_none());
        assert!(world.is_empty());
    }

    #[test]
    fn rotations_round_trip_through_rapier() {
        use cgmath::{InnerSpace, Rotation3, Vector3 as V3};

        let rotation =
            Quaternion::from_axis_angle(V3::new(0.0, 1.0, 0.0).normalize(), cgmath::Rad(0.75));
        let converted = from_rapier_rotation(to_rapier_rotation(rotation));
        assert!((converted.s - rotation.s).abs() < 1e-5);
        assert!((converted.v.y - rotation.v.y).abs() < 1e-5);
    }

    #[test]
    fn retaining_entities_drops_dead_bodies() {
        let mut world = world_with_gravity();
        let keep = Entity::new(0, 0);
        let dead = Entity::new(1, 0);
        spawn_ball(&mut world, keep, 1.0);
        spawn_ball(&mut world, dead, 1.0);

        let removed = world.retain_entities(|entity| *entity == keep);
        assert_eq!(removed.len(), 1);
        assert!(world.handle_for(keep).is_some());
        assert!(world.handle_for(dead).is_none());
    }
}
