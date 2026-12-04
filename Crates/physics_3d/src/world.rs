//! The Rapier 3D world wrapper.
//!
//! All Rapier types stay inside this module. Callers work with
//! [`PhysicsHandle`], [`PhysicsPose3D`], and [`Collider3D`].

use cgmath::{InnerSpace, Point3, Quaternion, Vector3};
use hashbrown::HashMap;
use ignit_ecs::Entity;
use ignit_physics::{
    BodyKind, FixedStep, HandleRegistry, PhysicsHandle, PhysicsPose3D, QueryFilter,
};
use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::{
    ActiveCollisionTypes, ActiveEvents, ColliderBuilder, ColliderHandle, Group, InteractionGroups,
    InteractionTestMode, PhysicsWorld, Pose, QueryFilter as RapierQueryFilter, Ray,
    RigidBodyBuilder, RigidBodyHandle, SharedShape, Vector,
};

use crate::components::{
    CharacterController3D, CharacterState3D, Collider3D, ColliderShape3D, CombineRule3D,
    RigidBody3D,
};
use crate::convert::{
    from_rapier_point, from_rapier_rotation, to_rapier_point, to_rapier_rotation, to_rapier_vector,
};
use crate::events::{CollisionEvent3D, CollisionEventCollector, ContactEvent3D};
use crate::queries::{Hit3D, Intersection3D, PointProjection3D};

#[derive(Debug, Clone, Copy)]
struct CharacterRecord {
    config: CharacterController3D,
    vertical_velocity: f32,
    grounded: bool,
    is_sliding_down_slope: bool,
    jump_requested: bool,
}

impl CharacterRecord {
    fn new(config: CharacterController3D) -> Self {
        Self {
            config,
            vertical_velocity: 0.0,
            grounded: false,
            is_sliding_down_slope: false,
            jump_requested: false,
        }
    }
}
#[derive(Debug, Clone, Copy)]
struct BodyRecord {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
    character: Option<CharacterRecord>,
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
    collider_owners: HashMap<ColliderHandle, PhysicsHandle>,
    events: CollisionEventCollector,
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
            collider_owners: HashMap::new(),
            events: CollisionEventCollector::new(),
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

    /// The physics handle that owns `collider`.
    pub fn owner_of(&self, collider: ColliderHandle) -> Option<PhysicsHandle> {
        self.collider_owners.get(&collider).copied()
    }

    fn owner_entity(&self, collider: ColliderHandle) -> Option<(Entity, PhysicsHandle)> {
        let handle = self.owner_of(collider)?;
        Some((self.entities.element(handle)?, handle))
    }

    /// Translates the shared query filter into Rapier's.
    ///
    /// Layer matching keeps the engine's symmetric semantics: both sides must
    /// accept the other, which is `InteractionTestMode::And` in Rapier.
    fn rapier_query_filter<'a>(&'a self, filter: &QueryFilter) -> RapierQueryFilter<'a> {
        let mut query = RapierQueryFilter::default();
        if !filter.include_sensors {
            query = query.exclude_sensors();
        }
        query.groups = Some(InteractionGroups::new(
            Group::from_bits_truncate(filter.layers.memberships()),
            Group::from_bits_truncate(filter.layers.filters()),
            InteractionTestMode::And,
        ));
        if let Some(handle) = filter.exclude
            && let Some(record) = self.records.get(&handle)
        {
            query = query.exclude_rigid_body(record.body);
        }
        query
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
            to_rapier_point(pose.position),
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
                character: None,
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
            self.collider_owners.remove(&existing);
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

        self.collider_owners.insert(handle, physics_handle);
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
            self.collider_owners.remove(&collider);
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
        Some(PhysicsPose3D::new(
            from_rapier_point(body.translation()),
            from_rapier_rotation(*body.rotation()),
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

        body.set_translation(to_rapier_point(pose.position), true);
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

        body.set_linvel(to_rapier_vector(velocity), true);
        body.set_angvel(to_rapier_vector(angular), true);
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
            to_rapier_point(pose.position),
            to_rapier_rotation(pose.rotation),
        ));
        true
    }

    /// Casts a ray from `origin` along `direction` and returns the first hit.
    pub fn cast_ray(
        &self,
        origin: Point3<f32>,
        direction: Vector3<f32>,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<Hit3D> {
        let direction = normalized(direction)?;
        if !max_distance.is_finite() || max_distance < 0.0 {
            return None;
        }

        let ray = Ray::new(
            Vector::new(origin.x, origin.y, origin.z),
            Vector::new(direction.x, direction.y, direction.z),
        );
        let (collider, hit) = self.world.cast_ray_and_get_normal(
            &ray,
            max_distance,
            true,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        let hit_point = ray.point_at(hit.time_of_impact);

        Some(Hit3D {
            entity,
            handle,
            distance: hit.time_of_impact,
            point: Point3::new(hit_point.x, hit_point.y, hit_point.z),
            normal: Vector3::new(hit.normal.x, hit.normal.y, hit.normal.z),
        })
    }

    /// Sweeps `shape` from `origin` by `displacement` and returns the first hit.
    pub fn cast_shape(
        &self,
        origin: Point3<f32>,
        rotation: Quaternion<f32>,
        shape: &ColliderShape3D,
        displacement: Vector3<f32>,
        filter: &QueryFilter,
    ) -> Option<Hit3D> {
        let length = displacement.magnitude();
        if !length.is_finite() || length <= f32::EPSILON {
            return None;
        }

        let shape = shared_shape(shape)?;
        let pose = Pose::from_parts(
            Vector::new(origin.x, origin.y, origin.z),
            to_rapier_rotation(rotation),
        );
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: true,
        };

        let (collider, hit) = self.world.cast_shape(
            &pose,
            Vector::new(displacement.x, displacement.y, displacement.z),
            shape.as_ref(),
            options,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        Some(Hit3D {
            entity,
            handle,
            distance: hit.time_of_impact * length,
            point: Point3::new(hit.witness1.x, hit.witness1.y, hit.witness1.z),
            normal: Vector3::new(hit.normal1.x, hit.normal1.y, hit.normal1.z),
        })
    }

    /// Projects `point` onto the closest collider within `max_distance`.
    pub fn project_point(
        &self,
        point: Point3<f32>,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<PointProjection3D> {
        if !max_distance.is_finite() || max_distance < 0.0 {
            return None;
        }

        let (collider, projection) = self.world.project_point(
            Vector::new(point.x, point.y, point.z),
            max_distance,
            false,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        let projected = Point3::new(projection.point.x, projection.point.y, projection.point.z);

        Some(PointProjection3D {
            entity,
            handle,
            point: projected,
            distance: (projected - point).magnitude(),
            is_inside: projection.is_inside,
        })
    }

    /// Every collider overlapping `shape` at `origin` with `rotation`.
    pub fn intersections_with_shape(
        &self,
        origin: Point3<f32>,
        rotation: Quaternion<f32>,
        shape: &ColliderShape3D,
        filter: &QueryFilter,
    ) -> Vec<Intersection3D> {
        let Some(shape) = shared_shape(shape) else {
            return Vec::new();
        };
        let pose = Pose::from_parts(
            Vector::new(origin.x, origin.y, origin.z),
            to_rapier_rotation(rotation),
        );

        self.world
            .query_pipeline_with_filter(self.rapier_query_filter(filter))
            .intersect_shape(pose, shape.as_ref())
            .filter_map(|(collider, _)| {
                let (entity, handle) = self.owner_entity(collider)?;
                Some(Intersection3D { entity, handle })
            })
            .collect()
    }

    /// Every collider that contains `point`.
    pub fn intersections_with_point(
        &self,
        point: Point3<f32>,
        filter: &QueryFilter,
    ) -> Vec<Intersection3D> {
        self.world
            .intersect_point(
                Vector::new(point.x, point.y, point.z),
                self.rapier_query_filter(filter),
            )
            .filter_map(|(collider, _)| {
                let (entity, handle) = self.owner_entity(collider)?;
                Some(Intersection3D { entity, handle })
            })
            .collect()
    }

    /// Enables the character controller on `entity`.
    pub fn set_character_controller(
        &mut self,
        entity: Entity,
        config: CharacterController3D,
    ) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(record) = self.records.get(&handle) else {
            return false;
        };
        if record.collider.is_none() {
            return false;
        }
        let Some(body) = self.world.bodies.get(record.body) else {
            return false;
        };
        if !body.is_kinematic() {
            return false;
        }

        let Some(record) = self.records.get_mut(&handle) else {
            return false;
        };
        match record.character.as_mut() {
            Some(character) => character.config = config,
            None => record.character = Some(CharacterRecord::new(config)),
        }
        true
    }

    /// Disables the character controller on `entity`, keeping its body.
    pub fn clear_character_controller(&mut self, entity: Entity) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        self.records
            .get_mut(&handle)
            .and_then(|record| record.character.take())
            .is_some()
    }

    pub fn is_character(&self, entity: Entity) -> bool {
        self.handle_for(entity)
            .and_then(|handle| self.records.get(&handle))
            .is_some_and(|record| record.character.is_some())
    }

    pub fn character_entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.records.iter().filter_map(|(handle, record)| {
            record.character.as_ref()?;
            self.entities.element(*handle)
        })
    }

    /// Queues a jump for the next step.
    pub fn request_jump(&mut self, entity: Entity) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        let Some(character) = self
            .records
            .get_mut(&handle)
            .and_then(|record| record.character.as_mut())
        else {
            return false;
        };
        character.jump_requested = true;
        true
    }

    /// The character state from the last completed step.
    pub fn character_state(&self, entity: Entity) -> Option<CharacterState3D> {
        let handle = self.handle_for(entity)?;
        let character = self.records.get(&handle)?.character.as_ref()?;
        Some(CharacterState3D {
            grounded: character.grounded,
            vertical_velocity: character.vertical_velocity,
            is_sliding_down_slope: character.is_sliding_down_slope,
        })
    }

    /// Advances the simulation by exactly one fixed step.
    pub fn step(&mut self) {
        let dt = self.clock.step();
        self.world.integration_parameters.dt = dt;
        self.move_characters(dt);
        self.world.step_with_events(&(), &self.events);
    }

    pub fn step_with_events(&mut self, events: &dyn rapier3d::prelude::EventHandler) {
        self.world.step_with_events(&(), events);
    }

    fn move_characters(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        let handles: Vec<PhysicsHandle> = self
            .records
            .iter()
            .filter_map(|(handle, record)| record.character.is_some().then_some(*handle))
            .collect();

        for handle in handles {
            self.move_character(handle, dt);
        }
    }

    fn move_character(&mut self, handle: PhysicsHandle, dt: f32) {
        let Some(record) = self.records.get(&handle).copied() else {
            return;
        };
        let (Some(mut character), Some(collider_handle)) = (record.character, record.collider)
        else {
            return;
        };
        let Some(collider) = self.world.colliders.get(collider_handle) else {
            return;
        };
        let Some(body) = self.world.bodies.get(record.body) else {
            return;
        };
        let body_position = body.translation();

        if character.jump_requested {
            if character.grounded {
                character.vertical_velocity = character.config.jump_speed.max(0.0);
            }
            character.jump_requested = false;
        }
        if character.grounded && character.vertical_velocity < 0.0 {
            character.vertical_velocity = 0.0;
        }

        character.vertical_velocity += self.world.gravity.y * character.config.gravity_scale * dt;
        if !character.vertical_velocity.is_finite() {
            character.vertical_velocity = 0.0;
        }

        let velocity =
            character.config.desired_velocity + Vector3::new(0.0, character.vertical_velocity, 0.0);
        let desired = Vector::new(velocity.x, velocity.y, velocity.z) * dt;
        let desired = if desired.x.is_finite() && desired.y.is_finite() && desired.z.is_finite() {
            desired
        } else {
            Vector::ZERO
        };

        let movement = character_controller(&character.config).move_shape(
            dt,
            &self.world.query_pipeline_with_filter(
                RapierQueryFilter::new()
                    .exclude_rigid_body(record.body)
                    .exclude_sensors()
                    .groups(collider.collision_groups()),
            ),
            collider.shape(),
            collider.position(),
            desired,
            |_| {},
        );

        if let Some(body) = self.world.bodies.get_mut(record.body) {
            body.set_next_kinematic_translation(body_position + movement.translation);
        }

        character.grounded = movement.grounded;
        character.is_sliding_down_slope = movement.is_sliding_down_slope;
        if let Some(record) = self.records.get_mut(&handle) {
            record.character = Some(character);
        }
    }

    /// Drains the collision events of the steps run since the last drain.
    pub fn drain_collision_events(&self) -> Vec<CollisionEvent3D> {
        self.events
            .drain_collisions()
            .into_iter()
            .filter_map(|pending| {
                let (a, _) = self.owner_entity(pending.a)?;
                let (b, _) = self.owner_entity(pending.b)?;
                Some(CollisionEvent3D::new(a, b, pending.phase, pending.sensor))
            })
            .collect()
    }

    /// Drains the contact-force events of the steps run since the last drain.
    pub fn drain_contact_events(&self) -> Vec<ContactEvent3D> {
        self.events
            .drain_contacts()
            .into_iter()
            .filter_map(|pending| {
                let (a, _) = self.owner_entity(pending.a)?;
                let (b, _) = self.owner_entity(pending.b)?;
                Some(ContactEvent3D::new(a, b, pending.total_force_magnitude))
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.world.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.world.bodies.is_empty()
    }
}

fn normalized(direction: Vector3<f32>) -> Option<Vector3<f32>> {
    let length = direction.magnitude();
    if !length.is_finite() || length <= f32::EPSILON {
        None
    } else {
        Some(direction / length)
    }
}

/// Builds the Rapier shape used by shape casts and overlap tests.
fn shared_shape(shape: &ColliderShape3D) -> Option<SharedShape> {
    match shape {
        ColliderShape3D::Cuboid { half_extents } => Some(SharedShape::cuboid(
            half_extents.x.max(0.0),
            half_extents.y.max(0.0),
            half_extents.z.max(0.0),
        )),
        ColliderShape3D::Ball { radius } => Some(SharedShape::ball(radius.max(0.0))),
        ColliderShape3D::Capsule {
            half_height,
            radius,
        } => Some(SharedShape::capsule_y(
            half_height.max(0.0),
            radius.max(0.0),
        )),
        ColliderShape3D::ConvexPolygon { points } => {
            let points: Vec<Vector> = points
                .iter()
                .map(|point| Vector::new(point.x, point.y, point.z))
                .collect();
            SharedShape::convex_hull(&points)
        }
    }
}

fn character_controller(config: &CharacterController3D) -> KinematicCharacterController {
    let mut controller = KinematicCharacterController {
        offset: CharacterLength::Absolute(config.offset.max(0.0)),
        slide: config.slide,
        max_slope_climb_angle: cgmath::Deg(config.max_slope_climb_angle).0,
        min_slope_slide_angle: cgmath::Deg(config.min_slope_slide_angle).0,
        snap_to_ground: config
            .snap_to_ground
            .map(|distance| CharacterLength::Absolute(distance.max(0.0))),
        ..KinematicCharacterController::default()
    };

    if let Some(autostep) = config.autostep {
        controller.autostep = Some(CharacterAutostep {
            max_height: CharacterLength::Absolute(autostep.max_height.max(0.0)),
            min_width: CharacterLength::Absolute(autostep.min_width.max(0.0)),
            include_dynamic_bodies: autostep.include_dynamic_bodies,
        });
    }

    controller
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

    let mut active_events = ActiveEvents::COLLISION_EVENTS;
    let contact_force_threshold = collider.contact_force_threshold.unwrap_or(0.0);
    if collider.contact_force_threshold.is_some() {
        active_events |= ActiveEvents::CONTACT_FORCE_EVENTS;
    }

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
            .restitution_combine_rule(combine_rule(collider.restitution_combine))
            // Rapier's default omits kinematic-fixed pairs, which would hide a
            // fixed trigger from a kinematic character.
            .active_collision_types(ActiveCollisionTypes::all())
            .active_events(active_events)
            .contact_force_event_threshold(contact_force_threshold),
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
    use cgmath::{Point3, Quaternion};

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
