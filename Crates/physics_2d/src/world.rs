//! The Rapier 2D world wrapper.
//!
//! All Rapier types stay inside this module. Callers work with
//! [`PhysicsHandle`], [`PhysicsPose2D`], and [`Collider2D`].

use std::time::{Duration, Instant};

use cgmath::{InnerSpace, Point2, Vector2, Vector3};
use hashbrown::HashMap;
use ignit_2d::ColliderShape;
use ignit_ecs::Entity;
use ignit_physics::{
    BodyKind, FixedStep, HandleRegistry, PhysicsDiagnostics, PhysicsHandle, PhysicsPose2D,
    PhysicsStageTimings, QueryFilter,
};
use rapier2d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier2d::parry::query::ShapeCastOptions;
use rapier2d::parry::shape::Shape;
use rapier2d::prelude::{
    ActiveCollisionTypes, ActiveEvents, ColliderBuilder, ColliderHandle, Group, InteractionGroups,
    InteractionTestMode, PhysicsWorld, Pose, QueryFilter as RapierQueryFilter, Ray,
    RigidBodyBuilder, RigidBodyHandle, SharedShape, Vector,
};

use crate::components::{CharacterController2D, CharacterState2D, Collider2D, RigidBody2D};
use crate::convert::{
    from_rapier_point, from_rapier_rotation, to_rapier_point, to_rapier_rotation,
};
use crate::events::{CollisionEvent2D, CollisionEventCollector, ContactEvent2D};
use crate::queries::{Hit2D, Intersection2D, PointProjection2D};

/// Per-frame accumulators for the performance diagnostics.
#[derive(Debug, Clone, Copy, Default)]
struct StepStats {
    step_ms: f32,
    stages: PhysicsStageTimings,
    contact_pairs: usize,
    contacts: usize,
    constraints: usize,
}

/// Per-body bookkeeping: the Rapier handles behind a [`PhysicsHandle`].
#[derive(Debug, Clone, Copy)]
struct BodyRecord {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
    character: Option<CharacterRecord>,
}

/// Character-specific state that outlives a single step.
#[derive(Debug, Clone, Copy)]
struct CharacterRecord {
    config: CharacterController2D,
    vertical_velocity: f32,
    grounded: bool,
    jump_requested: bool,
    is_sliding_down_slope: bool,
}

impl CharacterRecord {
    fn new(config: CharacterController2D) -> Self {
        Self {
            config,
            vertical_velocity: 0.0,
            grounded: false,
            jump_requested: false,
            is_sliding_down_slope: false,
        }
    }
}

/// A body's confirmed state, for debug drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebugBody2D {
    /// The entity that owns the body.
    pub entity: Entity,
    /// The pose the solver has, in metres and radians.
    pub pose: PhysicsPose2D,
    /// Dynamic, kinematic, or static.
    pub kind: BodyKind,
    /// Whether the body is currently asleep.
    pub sleeping: bool,
}

/// A collider's shape and world pose, for debug drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct DebugCollider2D {
    /// The entity that owns the collider.
    pub entity: Entity,
    /// The collider's world pose, including its offset from the body.
    pub pose: PhysicsPose2D,
    /// The local-space shape to draw at [`Self::pose`].
    pub shape: ColliderShape,
    /// The kind of body the collider belongs to.
    pub kind: BodyKind,
    /// Sensors report overlaps but do not push.
    pub sensor: bool,
    /// Whether the owning body is currently asleep.
    pub sleeping: bool,
}

/// A narrow-phase contact point, for debug drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DebugContact2D {
    /// The first collider's entity.
    pub entity_a: Entity,
    /// The second collider's entity.
    pub entity_b: Entity,
    /// The contact point in world space.
    pub point: Point2<f32>,
    /// The unit contact normal, pointing from `entity_a` towards `entity_b`.
    pub normal: Vector2<f32>,
    /// Penetration depth, positive when the shapes overlap.
    pub depth: f32,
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
    /// Reverse lookup from Rapier colliders to the engine handle that owns them.
    ///
    /// Queries and events speak in collider handles; gameplay speaks in entities.
    collider_owners: HashMap<ColliderHandle, PhysicsHandle>,
    /// Raw Rapier events collected while stepping, resolved on drain.
    events: CollisionEventCollector,
    pixels_per_meter: f32,
    step_stats: StepStats,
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
            collider_owners: HashMap::new(),
            events: CollisionEventCollector::new(),
            pixels_per_meter: DEFAULT_PIXELS_PER_METER,
            step_stats: StepStats::default(),
        }
    }

    /// Creates a world with a custom gravity vector in metres per second².
    pub fn with_gravity(gravity: Vector2<f32>) -> Self {
        let mut world = Self::new();
        world.set_gravity(gravity);
        world
    }

    /// Sets world gravity in metres per second².
    pub fn set_gravity(&mut self, gravity: Vector2<f32>) {
        self.world.gravity = Vector::new(gravity.x, gravity.y);
    }

    /// Returns world gravity in metres per second².
    pub fn gravity(&self) -> Vector2<f32> {
        Vector2::new(self.world.gravity.x, self.world.gravity.y)
    }

    /// The fixed-step clock shared with the render interpolator.
    pub fn clock(&self) -> &FixedStep {
        &self.clock
    }

    /// Mutable access to the fixed-step clock, e.g. to change its rate.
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

    /// The engine handle that owns `collider`, if the collider is registered.
    ///
    /// Queries and collision events arrive as collider handles; this maps them
    /// back into the [`PhysicsHandle`] space used by the rest of the engine.
    pub fn owner_of(&self, collider: ColliderHandle) -> Option<PhysicsHandle> {
        self.collider_owners.get(&collider).copied()
    }

    /// Number of registered entities with a body.
    pub fn body_count(&self) -> usize {
        self.entities.len()
    }

    /// Clears the per-frame step accumulators.
    ///
    /// Call this once per frame before stepping. [`diagnostics`](Self::diagnostics)
    /// reports the accumulated cost of every step since the last reset.
    pub fn begin_frame(&mut self) {
        self.step_stats = StepStats::default();
    }

    /// Body counts, step cost, and solver workload for the debug panels.
    pub fn diagnostics(&self) -> PhysicsDiagnostics {
        let mut awake = 0;
        let mut sleeping = 0;
        for (_, body) in self.world.bodies.iter() {
            if body.is_sleeping() {
                sleeping += 1;
            } else {
                awake += 1;
            }
        }

        let collider_count = self
            .records
            .values()
            .filter(|record| record.collider.is_some())
            .count();
        let character_count = self
            .records
            .values()
            .filter(|record| record.character.is_some())
            .count();
        let gravity = self.gravity();

        PhysicsDiagnostics {
            body_count: self.entities.len(),
            awake,
            sleeping,
            collider_count,
            character_count,
            substeps: self.clock.last_substeps(),
            step_ms: self.step_stats.step_ms,
            stage: self.step_stats.stages,
            gravity: Vector3::new(gravity.x, gravity.y, 0.0),
            three_dimensional: false,
            contact_pairs: self.step_stats.contact_pairs,
            contacts: self.step_stats.contacts,
            constraints: self.step_stats.constraints,
            ..PhysicsDiagnostics::default()
        }
    }

    // -----------------------------------------------------------------------
    // Debug snapshots
    // -----------------------------------------------------------------------

    /// Every body's confirmed pose and kind, ordered by entity.
    ///
    /// Uses the state from the last completed step, not the interpolated render
    /// pose, so the debug overlay shows what the solver actually has.
    pub fn debug_bodies(&self) -> Vec<DebugBody2D> {
        let mut bodies: Vec<_> = self
            .entities
            .iter()
            .filter_map(|(entity, handle)| {
                let record = self.records.get(&handle)?;
                let body = self.world.bodies.get(record.body)?;
                Some(DebugBody2D {
                    entity,
                    pose: engine_pose(body.translation(), body.rotation().angle()),
                    kind: body_kind(body),
                    sleeping: body.is_sleeping(),
                })
            })
            .collect();

        bodies.sort_by_key(|body| (body.entity.index, body.entity.generation));
        bodies
    }

    /// Every collider's shape and world pose, ordered by entity.
    ///
    /// Shapes stay local, so drawing them at [`DebugCollider2D::pose`] shows the
    /// collider as the solver sees it, including its offset from the body.
    pub fn debug_colliders(&self) -> Vec<DebugCollider2D> {
        let mut colliders: Vec<_> = self
            .entities
            .iter()
            .filter_map(|(entity, handle)| {
                let record = self.records.get(&handle)?;
                let collider_handle = record.collider?;
                let collider = self.world.colliders.get(collider_handle)?;
                let (shape, pose) = debug_shape(collider.shape(), collider.position());
                let body = self.world.bodies.get(record.body)?;

                Some(DebugCollider2D {
                    entity,
                    pose,
                    shape,
                    kind: body_kind(body),
                    sensor: collider.is_sensor(),
                    sleeping: body.is_sleeping(),
                })
            })
            .collect();

        colliders.sort_by_key(|collider| (collider.entity.index, collider.entity.generation));
        colliders
    }

    /// Contact points from the narrow phase as of the last completed step.
    ///
    /// Points are in world space, the normal points from `entity_a` towards
    /// `entity_b`, and `depth` is positive for penetration. Speculative
    /// contacts (still separated) are skipped.
    pub fn debug_contacts(&self) -> Vec<DebugContact2D> {
        let mut contacts = Vec::new();

        for pair in self.world.contact_pairs() {
            let Some((entity_a, _)) = self.owner_entity(pair.collider1) else {
                continue;
            };
            let Some((entity_b, _)) = self.owner_entity(pair.collider2) else {
                continue;
            };
            let Some(collider) = self.world.colliders.get(pair.collider1) else {
                continue;
            };

            for manifold in pair.manifolds() {
                let normal = Vector2::new(manifold.data.normal.x, manifold.data.normal.y);
                for contact in &manifold.points {
                    if contact.dist > 0.0 {
                        continue;
                    }

                    let local = Vector::new(contact.local_p1.x, contact.local_p1.y);
                    let world = collider.position().transform_point(local);
                    contacts.push(DebugContact2D {
                        entity_a,
                        entity_b,
                        point: Point2::new(world.x, world.y),
                        normal,
                        depth: -contact.dist,
                    });
                }
            }
        }

        contacts.sort_by_key(|contact| {
            (
                contact.entity_a.index,
                contact.entity_a.generation,
                contact.entity_b.index,
                contact.entity_b.generation,
            )
        });
        contacts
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
        .translation(to_rapier_point(pose.position))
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
                character: None,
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
            self.collider_owners.remove(&existing);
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

        self.collider_owners.insert(handle, physics_handle);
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

    /// Resolves a Rapier collider to the entity and handle that own it.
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

    /// The confirmed pose of `entity`, if it has a body.
    pub fn pose(&self, entity: Entity) -> Option<PhysicsPose2D> {
        let handle = self.handle_for(entity)?;
        let record = self.records.get(&handle)?;
        let body = self.world.bodies.get(record.body)?;

        Some(PhysicsPose2D::new(
            from_rapier_point(body.translation()),
            from_rapier_rotation(*body.rotation()),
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

        body.set_translation(to_rapier_point(pose.position), true);
        body.set_rotation(to_rapier_rotation(pose.rotation), true);
        body.set_linvel(Vector::new(0.0, 0.0), true);
        body.set_angvel(0.0, true);

        // A teleport is a fresh start: old fall speed and grounded state would
        // otherwise carry over to the new position.
        if let Some(character) = self
            .records
            .get_mut(&handle)
            .and_then(|record| record.character.as_mut())
        {
            character.vertical_velocity = 0.0;
            character.grounded = false;
        }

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

        body.set_next_kinematic_position(Pose::new(to_rapier_point(pose.position), pose.rotation));
        true
    }

    /// Enables the character controller on `entity`.
    ///
    /// The body must be kinematic and have a collider; dynamic and fixed bodies,
    /// and collider-less bodies, are rejected with `false`. Re-configuring an
    /// existing character keeps its vertical velocity and grounded state.
    pub fn set_character_controller(
        &mut self,
        entity: Entity,
        config: CharacterController2D,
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
    ///
    /// Returns `true` when a controller was removed.
    pub fn clear_character_controller(&mut self, entity: Entity) -> bool {
        let Some(handle) = self.handle_for(entity) else {
            return false;
        };
        self.records
            .get_mut(&handle)
            .and_then(|record| record.character.take())
            .is_some()
    }

    /// Whether `entity` currently runs a character controller.
    pub fn is_character(&self, entity: Entity) -> bool {
        self.handle_for(entity)
            .and_then(|handle| self.records.get(&handle))
            .is_some_and(|record| record.character.is_some())
    }

    /// Every entity that currently runs a character controller.
    pub fn character_entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.records.iter().filter_map(|(handle, record)| {
            record.character.as_ref()?;
            self.entities.element(*handle)
        })
    }

    /// Queues a jump for the next step.
    ///
    /// Returns `false` when `entity` is not a character.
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
    pub fn character_state(&self, entity: Entity) -> Option<CharacterState2D> {
        let handle = self.handle_for(entity)?;
        let character = self.records.get(&handle)?.character.as_ref()?;
        Some(CharacterState2D {
            grounded: character.grounded,
            vertical_velocity: character.vertical_velocity,
            is_sliding_down_slope: character.is_sliding_down_slope,
        })
    }

    /// Casts a ray from `origin` along `direction` and returns the first hit.
    ///
    /// `direction` does not need to be normalized; `max_distance` is always in
    /// metres. Hits on colliders that are not registered to an entity are
    /// skipped, so every result names an entity.
    pub fn cast_ray(
        &self,
        origin: Point2<f32>,
        direction: Vector2<f32>,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<Hit2D> {
        let direction = normalized(direction)?;
        if !max_distance.is_finite() || max_distance < 0.0 {
            return None;
        }

        let ray = Ray::new(
            Vector::new(origin.x, origin.y),
            Vector::new(direction.x, direction.y),
        );
        let (collider, hit) = self.world.cast_ray_and_get_normal(
            &ray,
            max_distance,
            true,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        let hit_point = ray.point_at(hit.time_of_impact);

        Some(Hit2D {
            entity,
            handle,
            distance: hit.time_of_impact,
            point: Point2::new(hit_point.x, hit_point.y),
            normal: Vector2::new(hit.normal.x, hit.normal.y),
        })
    }

    /// Sweeps `shape` from `origin` by `displacement` and returns the first hit.
    ///
    /// `rotation` is the shape's angle in radians. `displacement` is the whole
    /// motion of the sweep, not a velocity, so the reported distance is measured
    /// along it in metres.
    pub fn cast_shape(
        &self,
        origin: Point2<f32>,
        rotation: f32,
        shape: &ColliderShape,
        displacement: Vector2<f32>,
        filter: &QueryFilter,
    ) -> Option<Hit2D> {
        let length = displacement.magnitude();
        if !length.is_finite() || length <= f32::EPSILON {
            return None;
        }

        let shape = shared_shape(shape)?;
        let pose = Pose::new(Vector::new(origin.x, origin.y), rotation);
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: true,
        };

        let (collider, hit) = self.world.cast_shape(
            &pose,
            Vector::new(displacement.x, displacement.y),
            shape.as_ref(),
            options,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        Some(Hit2D {
            entity,
            handle,
            distance: hit.time_of_impact * length,
            point: Point2::new(hit.witness1.x, hit.witness1.y),
            normal: Vector2::new(hit.normal1.x, hit.normal1.y),
        })
    }

    /// Projects `point` onto the closest collider within `max_distance`.
    ///
    /// `is_inside` is set when the point is within a collider rather than
    /// outside it; the returned point is then on that collider's boundary.
    pub fn project_point(
        &self,
        point: Point2<f32>,
        max_distance: f32,
        filter: &QueryFilter,
    ) -> Option<PointProjection2D> {
        if !max_distance.is_finite() || max_distance < 0.0 {
            return None;
        }

        let (collider, projection) = self.world.project_point(
            Vector::new(point.x, point.y),
            max_distance,
            false,
            self.rapier_query_filter(filter),
        )?;

        let (entity, handle) = self.owner_entity(collider)?;
        let projected = Point2::new(projection.point.x, projection.point.y);

        Some(PointProjection2D {
            entity,
            handle,
            point: projected,
            distance: (projected - point).magnitude(),
            is_inside: projection.is_inside,
        })
    }

    /// Every collider overlapping `shape` at `origin` with `rotation`.
    ///
    /// Useful for overlap tests, e.g. a trigger volume that checks the player.
    pub fn intersections_with_shape(
        &self,
        origin: Point2<f32>,
        rotation: f32,
        shape: &ColliderShape,
        filter: &QueryFilter,
    ) -> Vec<Intersection2D> {
        let Some(shape) = shared_shape(shape) else {
            return Vec::new();
        };
        let pose = Pose::new(Vector::new(origin.x, origin.y), rotation);

        self.world
            .query_pipeline_with_filter(self.rapier_query_filter(filter))
            .intersect_shape(pose, shape.as_ref())
            .filter_map(|(collider, _)| {
                let (entity, handle) = self.owner_entity(collider)?;
                Some(Intersection2D { entity, handle })
            })
            .collect()
    }

    /// Every collider that contains `point`.
    pub fn intersections_with_point(
        &self,
        point: Point2<f32>,
        filter: &QueryFilter,
    ) -> Vec<Intersection2D> {
        self.world
            .intersect_point(
                Vector::new(point.x, point.y),
                self.rapier_query_filter(filter),
            )
            .filter_map(|(collider, _)| {
                let (entity, handle) = self.owner_entity(collider)?;
                Some(Intersection2D { entity, handle })
            })
            .collect()
    }

    /// Advances the simulation by exactly one fixed step.
    ///
    /// Characters move before the solver runs, so their motion reaches the
    /// solver as a kinematic target and can push dynamic bodies.
    ///
    /// Collision and contact events are buffered internally; call
    /// [`drain_collision_events`](Self::drain_collision_events) or
    /// [`drain_contact_events`](Self::drain_contact_events) to read them once
    /// the step is done.
    pub fn step(&mut self) {
        let started = Instant::now();
        let dt = self.clock.step();
        // Keep integration in lockstep with the fixed-step clock; otherwise a
        // custom rate would still simulate at Rapier's own default timestep.
        self.world.integration_parameters.dt = dt;

        self.move_characters(dt);
        self.world.step_with_events(&(), &self.events);
        self.record_step(started.elapsed());
    }

    /// Accumulates the cost of one completed step into the frame diagnostics.
    fn record_step(&mut self, elapsed: Duration) {
        let counters = &self.world.physics_pipeline.counters;

        self.step_stats.step_ms += elapsed.as_secs_f32() * 1000.0;
        self.step_stats.stages.update_ms += counters.stages.update_time.time_ms() as f32;
        self.step_stats.stages.broad_phase_ms += counters.cd.broad_phase_time.time_ms() as f32;
        self.step_stats.stages.narrow_phase_ms += counters.cd.narrow_phase_time.time_ms() as f32;
        self.step_stats.stages.island_ms +=
            counters.stages.island_construction_time.time_ms() as f32;
        self.step_stats.stages.solver_ms += counters.stages.solver_time.time_ms() as f32;
        self.step_stats.stages.ccd_ms += counters.stages.ccd_time.time_ms() as f32;
        self.step_stats.contact_pairs += counters.cd.ncontact_pairs;
        self.step_stats.contacts += counters.solver.ncontacts;
        self.step_stats.constraints += counters.solver.nconstraints;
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
            character.config.desired_velocity + Vector2::new(0.0, character.vertical_velocity);
        let desired = Vector::new(velocity.x * dt, velocity.y * dt);
        let desired = if desired.x.is_finite() && desired.y.is_finite() {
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
    ///
    /// Events whose colliders are no longer registered are dropped, so every
    /// reported event names two live entities.
    pub fn drain_collision_events(&self) -> Vec<CollisionEvent2D> {
        self.events
            .drain_collisions()
            .into_iter()
            .filter_map(|pending| {
                let (a, _) = self.owner_entity(pending.a)?;
                let (b, _) = self.owner_entity(pending.b)?;
                Some(CollisionEvent2D::new(a, b, pending.phase, pending.sensor))
            })
            .collect()
    }

    /// Drains the contact-force events of the steps run since the last drain.
    ///
    /// Only colliders built with
    /// [`Collider2D::with_contact_force_events`](crate::Collider2D::with_contact_force_events)
    /// produce them.
    pub fn drain_contact_events(&self) -> Vec<ContactEvent2D> {
        self.events
            .drain_contacts()
            .into_iter()
            .filter_map(|pending| {
                let (a, _) = self.owner_entity(pending.a)?;
                let (b, _) = self.owner_entity(pending.b)?;
                Some(ContactEvent2D::new(a, b, pending.total_force_magnitude))
            })
            .collect()
    }

    /// Number of bodies currently simulated.
    pub fn len(&self) -> usize {
        self.world.bodies.len()
    }

    /// Whether the world contains no bodies.
    pub fn is_empty(&self) -> bool {
        self.world.bodies.is_empty()
    }
}

/// Returns `direction` as a unit vector, or `None` when it has no length.
fn normalized(direction: Vector2<f32>) -> Option<Vector2<f32>> {
    let length = direction.magnitude();
    if !length.is_finite() || length <= f32::EPSILON {
        None
    } else {
        Some(direction / length)
    }
}

/// Builds the Rapier shape used by shape casts and overlap tests.
fn shared_shape(shape: &ColliderShape) -> Option<SharedShape> {
    match shape {
        ColliderShape::Cuboid { half_extents } => Some(SharedShape::cuboid(
            half_extents.x.max(0.0),
            half_extents.y.max(0.0),
        )),
        ColliderShape::Ball { radius } => Some(SharedShape::ball(radius.max(0.0))),
        ColliderShape::ConvexPolygon { points } => {
            let points: Vec<Vector> = points
                .iter()
                .map(|point| Vector::new(point.x, point.y))
                .collect();
            SharedShape::convex_hull(&points)
        }
    }
}

/// Translates the engine-side character settings into Rapier's controller.
fn character_controller(config: &CharacterController2D) -> KinematicCharacterController {
    KinematicCharacterController {
        up: Vector::Y,
        // Rapier requires a non-zero gap for numerical stability.
        offset: CharacterLength::Absolute(config.offset.max(1.0e-4)),
        slide: config.slide,
        autostep: config.autostep.map(|step| CharacterAutostep {
            max_height: CharacterLength::Absolute(step.max_height.max(0.0)),
            min_width: CharacterLength::Absolute(step.min_width.max(0.0)),
            include_dynamic_bodies: step.include_dynamic_bodies,
        }),
        snap_to_ground: config
            .snap_to_ground
            .map(|distance| CharacterLength::Absolute(distance.max(0.0))),
        max_slope_climb_angle: sanitized_angle(config.max_slope_climb_angle),
        min_slope_slide_angle: sanitized_angle(config.min_slope_slide_angle),
        normal_nudge_factor: 1.0e-4,
    }
}

/// Converts degrees to radians, clamping to `0..=90` and rejecting NaN.
fn sanitized_angle(degrees: f32) -> f32 {
    if degrees.is_finite() {
        degrees.clamp(0.0, 90.0).to_radians()
    } else {
        std::f32::consts::FRAC_PI_4
    }
}

/// Builds a Rapier collider from the engine-side description.
/// Maps a Rapier body to the engine's body kind.
fn body_kind(body: &rapier2d::prelude::RigidBody) -> BodyKind {
    if body.is_dynamic() {
        BodyKind::Dynamic
    } else if body.is_kinematic() {
        BodyKind::Kinematic
    } else {
        BodyKind::Static
    }
}

/// Converts a Rapier translation and rotation into an engine pose.
fn engine_pose(translation: Vector, rotation: f32) -> PhysicsPose2D {
    PhysicsPose2D::new(from_rapier_point(translation), rotation)
}

/// Rotates a 2D vector counter-clockwise by `rotation` radians.
fn rotate(rotation: f32, vector: Vector2<f32>) -> Vector2<f32> {
    let (sin, cos) = rotation.sin_cos();
    Vector2::new(
        vector.x * cos - vector.y * sin,
        vector.x * sin + vector.y * cos,
    )
}

/// Converts a Rapier collider shape into the engine's collider vocabulary.
///
/// The engine only creates balls, cuboids, and convex polygons; anything else
/// falls back to the shape's local AABB so it still shows up in the overlay.
fn debug_shape(shape: &dyn Shape, position: &Pose) -> (ColliderShape, PhysicsPose2D) {
    let mut pose = engine_pose(position.translation, position.rotation.angle());

    if let Some(ball) = shape.as_ball() {
        return (
            ColliderShape::Ball {
                radius: ball.radius,
            },
            pose,
        );
    }

    if let Some(cuboid) = shape.as_cuboid() {
        return (
            ColliderShape::Cuboid {
                half_extents: Vector2::new(cuboid.half_extents.x, cuboid.half_extents.y),
            },
            pose,
        );
    }

    if let Some(polygon) = shape.as_convex_polygon() {
        return (
            ColliderShape::ConvexPolygon {
                points: polygon
                    .points()
                    .iter()
                    .map(|point| Vector2::new(point.x, point.y))
                    .collect(),
            },
            pose,
        );
    }

    let aabb = shape.compute_local_aabb();
    let centre = (aabb.mins + aabb.maxs) * 0.5;
    pose.position += rotate(pose.rotation, Vector2::new(centre.x, centre.y));

    (
        ColliderShape::Cuboid {
            half_extents: Vector2::new(
                (aabb.maxs.x - aabb.mins.x).abs() * 0.5,
                (aabb.maxs.y - aabb.mins.y).abs() * 0.5,
            ),
        },
        pose,
    )
}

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

    let mut active_events = ActiveEvents::COLLISION_EVENTS;
    let contact_force_threshold = collider.contact_force_threshold.unwrap_or(0.0);
    if collider.contact_force_threshold.is_some() {
        active_events |= ActiveEvents::CONTACT_FORCE_EVENTS;
    }

    Some(
        builder
            .translation(Vector::new(collider.offset.x, collider.offset.y))
            .collision_groups(groups)
            .sensor(collider.sensor)
            .friction(collider.friction.max(0.0))
            .restitution(collider.restitution.clamp(0.0, 1.0))
            // Detect sensors against every body kind. Rapier's default omits
            // kinematic-fixed pairs, which would hide a fixed trigger from a
            // kinematic character controller.
            .active_collision_types(ActiveCollisionTypes::all())
            .active_events(active_events)
            .contact_force_event_threshold(contact_force_threshold),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_2d::ColliderShape;
    use ignit_physics::CollisionLayers;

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

    fn spawn_box(
        world: &mut PhysicsWorld2D,
        entity: Entity,
        position: Point2<f32>,
        collider: Collider2D,
    ) -> PhysicsHandle {
        world
            .insert_body(
                entity,
                &RigidBody2D::fixed(),
                PhysicsPose2D::from_position(position),
            )
            .expect("body registration");
        assert!(world.attach_collider(entity, &collider));
        // Queries read the broad phase, which is rebuilt at the start of a step.
        world.step();
        world.handle_for(entity).expect("handle")
    }

    fn centred_box(half_extents: Vector2<f32>) -> Collider2D {
        Collider2D::new(ColliderShape::Cuboid { half_extents })
    }

    #[test]
    fn raycasts_return_the_hit_entity_and_point() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        let handle = spawn_box(
            &mut world,
            entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)),
        );

        let hit = world
            .cast_ray(
                Point2::new(-5.0, 0.0),
                Vector2::new(2.0, 0.0),
                10.0,
                &QueryFilter::new(),
            )
            .expect("ray hit");

        assert_eq!(hit.entity, entity);
        assert_eq!(hit.handle, handle);
        assert!((hit.distance - 4.0).abs() < 1e-4, "{}", hit.distance);
        assert!((hit.point.x + 1.0).abs() < 1e-4);
        assert!(hit.normal.x < 0.0);

        // A miss reports nothing rather than a default hit.
        assert!(
            world
                .cast_ray(
                    Point2::new(-5.0, 5.0),
                    Vector2::new(1.0, 0.0),
                    10.0,
                    &QueryFilter::new(),
                )
                .is_none()
        );
    }

    #[test]
    fn raycasts_respect_filters() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        let player_layers = CollisionLayers::new(CollisionLayers::bit(0), CollisionLayers::bit(0));
        let handle = spawn_box(
            &mut world,
            entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)).with_layers(player_layers),
        );

        let origin = Point2::new(-5.0, 0.0);
        let direction = Vector2::new(1.0, 0.0);
        assert!(
            world
                .cast_ray(
                    origin,
                    direction,
                    10.0,
                    &QueryFilter::new().excluding(handle)
                )
                .is_none()
        );

        // A layer the box does not belong to must not observe it.
        let walls = CollisionLayers::new(CollisionLayers::bit(2), CollisionLayers::bit(2));
        assert!(
            world
                .cast_ray(
                    origin,
                    direction,
                    10.0,
                    &QueryFilter::new().with_layers(walls)
                )
                .is_none()
        );
    }

    #[test]
    fn shape_casts_report_the_hit_entity_and_distance() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        let handle = spawn_box(
            &mut world,
            entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)),
        );

        let hit = world
            .cast_shape(
                Point2::new(-5.0, 0.0),
                0.0,
                &ColliderShape::Ball { radius: 0.5 },
                Vector2::new(10.0, 0.0),
                &QueryFilter::new(),
            )
            .expect("shape hit");

        assert_eq!(hit.entity, entity);
        assert_eq!(hit.handle, handle);
        assert!((hit.distance - 3.5).abs() < 1e-3, "{}", hit.distance);
        assert!(hit.point.x < 0.0);
        assert!(hit.normal.x < 0.0);
    }

    #[test]
    fn point_projection_reports_inside_and_outside() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        spawn_box(
            &mut world,
            entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)),
        );

        let outside = world
            .project_point(Point2::new(2.0, 0.0), 10.0, &QueryFilter::new())
            .expect("projection");
        assert_eq!(outside.entity, entity);
        assert!(!outside.is_inside);
        assert!((outside.point.x - 1.0).abs() < 1e-4);
        assert!((outside.distance - 1.0).abs() < 1e-4);

        let inside = world
            .project_point(Point2::new(0.5, 0.0), 10.0, &QueryFilter::new())
            .expect("projection");
        assert!(inside.is_inside);
        assert!((inside.distance - 0.5).abs() < 1e-4);

        // Too far away is a miss.
        assert!(
            world
                .project_point(Point2::new(20.0, 0.0), 1.0, &QueryFilter::new())
                .is_none()
        );
    }

    #[test]
    fn shape_and_point_overlaps_report_entities() {
        let mut world = ball_world();
        let box_entity = Entity::new(0, 0);
        spawn_box(
            &mut world,
            box_entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)),
        );

        let overlapping = world.intersections_with_shape(
            Point2::new(1.2, 0.0),
            0.0,
            &ColliderShape::Ball { radius: 0.5 },
            &QueryFilter::new(),
        );
        assert_eq!(overlapping.len(), 1);
        assert_eq!(overlapping[0].entity, box_entity);

        let separated = world.intersections_with_shape(
            Point2::new(5.0, 0.0),
            0.0,
            &ColliderShape::Ball { radius: 0.5 },
            &QueryFilter::new(),
        );
        assert!(separated.is_empty());

        let inside = world.intersections_with_point(Point2::new(0.0, 0.0), &QueryFilter::new());
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].entity, box_entity);

        let outside = world.intersections_with_point(Point2::new(5.0, 0.0), &QueryFilter::new());
        assert!(outside.is_empty());
    }

    #[test]
    fn queries_can_ignore_sensors() {
        let mut world = ball_world();
        let entity = Entity::new(0, 0);
        spawn_box(
            &mut world,
            entity,
            Point2::new(0.0, 0.0),
            centred_box(Vector2::new(1.0, 1.0)).as_sensor(),
        );

        assert_eq!(
            world
                .intersections_with_point(Point2::new(0.0, 0.0), &QueryFilter::new())
                .len(),
            1
        );
        assert!(
            world
                .intersections_with_point(
                    Point2::new(0.0, 0.0),
                    &QueryFilter::new().with_sensors(false)
                )
                .is_empty()
        );
    }
}

#[cfg(test)]
mod character_tests {
    use super::*;
    use ignit_2d::ColliderShape;
    use ignit_physics::{PhysicsPose2D, QueryFilter};

    fn gravity_world() -> PhysicsWorld2D {
        let mut world = PhysicsWorld2D::new();
        world.set_gravity(Vector2::new(0.0, -10.0));
        world
    }

    fn spawn_static(
        world: &mut PhysicsWorld2D,
        entity: Entity,
        position: Point2<f32>,
        rotation: f32,
        collider: Collider2D,
    ) {
        world
            .insert_body(
                entity,
                &RigidBody2D::fixed(),
                PhysicsPose2D::new(position, rotation),
            )
            .expect("static body");
        assert!(world.attach_collider(entity, &collider));
    }

    fn spawn_character(
        world: &mut PhysicsWorld2D,
        entity: Entity,
        position: Point2<f32>,
        collider: Collider2D,
        controller: CharacterController2D,
    ) -> bool {
        world
            .insert_body(
                entity,
                &RigidBody2D::kinematic(),
                PhysicsPose2D::from_position(position),
            )
            .expect("character body");
        assert!(world.attach_collider(entity, &collider));
        world.set_character_controller(entity, controller)
    }

    fn ball_character() -> Collider2D {
        Collider2D::new(ColliderShape::Ball { radius: 0.5 })
    }

    fn box_character() -> Collider2D {
        box_collider(Vector2::new(0.4, 0.6))
    }

    fn floor(world: &mut PhysicsWorld2D, entity: Entity) {
        spawn_static(
            world,
            entity,
            Point2::new(0.0, -0.5),
            0.0,
            Collider2D::new(ColliderShape::Cuboid {
                half_extents: Vector2::new(10.0, 0.5),
            }),
        );
    }

    fn box_collider(half_extents: Vector2<f32>) -> Collider2D {
        Collider2D::new(ColliderShape::Cuboid { half_extents })
    }

    #[test]
    fn registration_requires_a_kinematic_body_with_a_collider() {
        let mut world = gravity_world();
        let pose = PhysicsPose2D::from_position(Point2::new(0.0, 0.0));

        let dynamic = Entity::new(0, 0);
        world
            .insert_body(dynamic, &RigidBody2D::dynamic(), pose)
            .unwrap();
        assert!(!world.set_character_controller(dynamic, CharacterController2D::new()));

        let bare = Entity::new(1, 0);
        world
            .insert_body(bare, &RigidBody2D::kinematic(), pose)
            .unwrap();
        assert!(!world.set_character_controller(Entity::new(9, 0), CharacterController2D::new()));
        assert!(!world.set_character_controller(bare, CharacterController2D::new()));

        let hero = Entity::new(2, 0);
        world
            .insert_body(hero, &RigidBody2D::kinematic(), pose)
            .unwrap();
        assert!(world.attach_collider(hero, &Collider2D::new(ColliderShape::Ball { radius: 0.5 })));
        assert!(world.set_character_controller(hero, CharacterController2D::new()));
        assert!(world.is_character(hero));
        assert_eq!(world.character_entities().count(), 1);

        assert!(world.clear_character_controller(hero));
        assert!(!world.is_character(hero));
        assert_eq!(world.character_entities().count(), 0);
    }

    #[test]
    fn a_character_falls_and_lands_on_the_floor() {
        let mut world = gravity_world();
        floor(&mut world, Entity::new(0, 0));

        let hero = Entity::new(1, 0);
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 3.0),
            ball_character(),
            CharacterController2D::new()
        ));

        for _ in 0..120 {
            world.step();
        }

        let pose = world.pose(hero).expect("character pose");
        let state = world.character_state(hero).expect("character state");
        assert!(state.grounded, "the character never landed");
        assert!(
            (pose.position.y - 0.5).abs() < 0.1,
            "unexpected rest height: {}",
            pose.position.y
        );
    }

    #[test]
    fn a_wall_stops_the_character() {
        let mut world = gravity_world();
        floor(&mut world, Entity::new(0, 0));
        spawn_static(
            &mut world,
            Entity::new(1, 0),
            Point2::new(3.0, 2.0),
            0.0,
            box_collider(Vector2::new(0.25, 2.0)),
        );

        let hero = Entity::new(2, 0);
        let controller = CharacterController2D::new().with_desired_velocity(Vector2::new(4.0, 0.0));
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 0.61),
            box_character(),
            controller
        ));

        for _ in 0..120 {
            world.step();
        }

        let x = world.pose(hero).unwrap().position.x;
        assert!(x < 2.5, "the character passed the wall: {x}");
        assert!(x > 1.0, "the character never reached the wall: {x}");
    }

    #[test]
    fn autostep_climbs_a_low_step() {
        let mut world = gravity_world();
        floor(&mut world, Entity::new(0, 0));
        spawn_static(
            &mut world,
            Entity::new(1, 0),
            Point2::new(2.0, 0.075),
            0.0,
            box_collider(Vector2::new(1.0, 0.075)),
        );

        let hero = Entity::new(2, 0);
        let controller = CharacterController2D::new().with_desired_velocity(Vector2::new(2.0, 0.0));
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 0.61),
            box_character(),
            controller
        ));

        for _ in 0..180 {
            world.step();
        }

        let pose = world.pose(hero).unwrap();
        assert!(
            pose.position.x > 3.0,
            "the character did not cross the step: {}",
            pose.position.x
        );
        assert!(
            pose.position.y > 0.6,
            "the character did not climb the step: {}",
            pose.position.y
        );
    }

    #[test]
    fn autostep_can_be_disabled() {
        let mut world = gravity_world();
        floor(&mut world, Entity::new(0, 0));
        spawn_static(
            &mut world,
            Entity::new(1, 0),
            Point2::new(2.0, 0.075),
            0.0,
            box_collider(Vector2::new(1.0, 0.075)),
        );

        let hero = Entity::new(2, 0);
        let controller = CharacterController2D::new()
            .without_autostep()
            .with_desired_velocity(Vector2::new(2.0, 0.0));
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 0.61),
            box_character(),
            controller
        ));

        for _ in 0..180 {
            world.step();
        }

        let pose = world.pose(hero).unwrap();
        assert!(
            pose.position.x < 0.8,
            "the character stepped up anyway: {}",
            pose.position.x
        );
        assert!(
            pose.position.y < 0.7,
            "the character rose without autostep: {}",
            pose.position.y
        );
    }

    #[test]
    fn a_jump_lifts_the_character_and_lands_again() {
        let mut world = gravity_world();
        floor(&mut world, Entity::new(0, 0));

        let hero = Entity::new(1, 0);
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 0.51),
            ball_character(),
            CharacterController2D::new()
        ));

        for _ in 0..30 {
            world.step();
        }
        let ground_y = world.pose(hero).unwrap().position.y;

        assert!(world.request_jump(hero));
        for _ in 0..20 {
            world.step();
        }
        let airborne_y = world.pose(hero).unwrap().position.y;
        assert!(
            airborne_y > ground_y + 0.1,
            "the jump did not lift the character: {airborne_y}"
        );

        for _ in 0..120 {
            world.step();
        }
        let state = world.character_state(hero).unwrap();
        assert!(state.grounded, "the character never landed after the jump");
        assert!(world.pose(hero).unwrap().position.y < ground_y + 0.1);
    }

    #[test]
    fn a_character_walks_up_a_shallow_slope() {
        let mut world = gravity_world();
        spawn_static(
            &mut world,
            Entity::new(0, 0),
            Point2::new(0.0, 0.0),
            20.0_f32.to_radians(),
            box_collider(Vector2::new(5.0, 0.4)),
        );

        let hero = Entity::new(1, 0);
        let controller = CharacterController2D::new().with_desired_velocity(Vector2::new(1.0, 0.0));
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(-2.0, 1.0),
            ball_character(),
            controller
        ));

        for _ in 0..30 {
            world.step();
        }
        let start = world.pose(hero).unwrap().position;

        for _ in 0..180 {
            world.step();
        }
        let end = world.pose(hero).unwrap().position;

        assert!(
            end.x > start.x + 1.0,
            "the character did not move along the slope: {} -> {}",
            start.x,
            end.x
        );
        assert!(
            end.y > start.y + 0.3,
            "the character did not climb the slope: {} -> {}",
            start.y,
            end.y
        );
    }

    #[test]
    fn teleporting_a_character_clears_its_fall_speed() {
        let mut world = gravity_world();
        let hero = Entity::new(0, 0);
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 5.0),
            ball_character(),
            CharacterController2D::new()
        ));

        for _ in 0..30 {
            world.step();
        }
        assert!(world.character_state(hero).unwrap().vertical_velocity < 0.0);

        world.teleport(hero, PhysicsPose2D::from_position(Point2::new(0.0, 6.0)));
        let state = world.character_state(hero).unwrap();
        assert_eq!(state.vertical_velocity, 0.0);
        assert!(!state.grounded);
    }

    #[test]
    fn characters_are_visible_to_queries() {
        let mut world = gravity_world();
        let hero = Entity::new(0, 0);
        assert!(spawn_character(
            &mut world,
            hero,
            Point2::new(0.0, 5.0),
            ball_character(),
            CharacterController2D::new()
        ));
        world.step();

        let hits = world.intersections_with_point(Point2::new(0.0, 5.0), &QueryFilter::new());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity, hero);
    }
}

#[cfg(test)]
mod debug_tests {
    use super::*;
    use ignit_2d::ColliderShape;
    use ignit_physics::PhysicsPose2D;

    fn gravity_world() -> PhysicsWorld2D {
        let mut world = PhysicsWorld2D::new();
        world.set_gravity(Vector2::new(0.0, -10.0));
        world
    }

    fn spawn(
        world: &mut PhysicsWorld2D,
        entity: Entity,
        body: &RigidBody2D,
        pose: PhysicsPose2D,
        collider: Collider2D,
    ) {
        world.insert_body(entity, body, pose).expect("body");
        assert!(world.attach_collider(entity, &collider));
    }

    #[test]
    fn colliders_report_their_shape_and_world_pose() {
        let mut world = gravity_world();
        let floor = Entity::new(0, 0);
        spawn(
            &mut world,
            floor,
            &RigidBody2D::fixed(),
            PhysicsPose2D::from_position(Point2::new(0.0, -0.5)),
            Collider2D::new(ColliderShape::Cuboid {
                half_extents: Vector2::new(5.0, 0.5),
            }),
        );

        let ball = Entity::new(1, 0);
        spawn(
            &mut world,
            ball,
            &RigidBody2D::dynamic(),
            PhysicsPose2D::new(Point2::new(2.0, 3.0), 0.5),
            Collider2D::new(ColliderShape::Ball { radius: 0.25 }).with_friction(0.1),
        );

        let colliders = world.debug_colliders();
        assert_eq!(colliders.len(), 2);

        assert_eq!(colliders[0].entity, floor);
        assert_eq!(colliders[0].kind, BodyKind::Static);
        assert_eq!(
            colliders[0].shape,
            ColliderShape::Cuboid {
                half_extents: Vector2::new(5.0, 0.5)
            }
        );

        assert_eq!(colliders[1].entity, ball);
        assert_eq!(colliders[1].kind, BodyKind::Dynamic);
        assert_eq!(colliders[1].shape, ColliderShape::Ball { radius: 0.25 });
        assert!((colliders[1].pose.position.x - 2.0).abs() < 1e-6);
        assert!((colliders[1].pose.position.y - 3.0).abs() < 1e-6);
        assert!((colliders[1].pose.rotation - 0.5).abs() < 1e-6);
    }

    #[test]
    fn collider_offsets_are_baked_into_the_debug_pose() {
        let mut world = gravity_world();
        let entity = Entity::new(0, 0);
        spawn(
            &mut world,
            entity,
            &RigidBody2D::fixed(),
            PhysicsPose2D::from_position(Point2::new(1.0, 0.0)),
            Collider2D {
                offset: Vector2::new(0.0, 2.0),
                ..Collider2D::new(ColliderShape::Ball { radius: 0.5 })
            },
        );

        let collider = &world.debug_colliders()[0];
        assert!((collider.pose.position.x - 1.0).abs() < 1e-6);
        assert!((collider.pose.position.y - 2.0).abs() < 1e-6);
    }

    #[test]
    fn sensors_are_flagged() {
        let mut world = gravity_world();
        spawn(
            &mut world,
            Entity::new(0, 0),
            &RigidBody2D::fixed(),
            PhysicsPose2D::default(),
            Collider2D::new(ColliderShape::Ball { radius: 1.0 }).as_sensor(),
        );

        assert!(world.debug_colliders()[0].sensor);
    }

    #[test]
    fn bodies_report_their_kind() {
        let mut world = gravity_world();
        spawn(
            &mut world,
            Entity::new(0, 0),
            &RigidBody2D::fixed(),
            PhysicsPose2D::default(),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );
        spawn(
            &mut world,
            Entity::new(1, 0),
            &RigidBody2D::dynamic(),
            PhysicsPose2D::from_position(Point2::new(0.0, 5.0)),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );
        spawn(
            &mut world,
            Entity::new(2, 0),
            &RigidBody2D::kinematic(),
            PhysicsPose2D::from_position(Point2::new(5.0, 5.0)),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );

        let bodies = world.debug_bodies();
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0].kind, BodyKind::Static);
        assert_eq!(bodies[1].kind, BodyKind::Dynamic);
        assert_eq!(bodies[2].kind, BodyKind::Kinematic);
    }

    #[test]
    fn a_resting_ball_reports_a_contact_point() {
        let mut world = gravity_world();
        spawn(
            &mut world,
            Entity::new(0, 0),
            &RigidBody2D::fixed(),
            PhysicsPose2D::from_position(Point2::new(0.0, -0.5)),
            Collider2D::new(ColliderShape::Cuboid {
                half_extents: Vector2::new(5.0, 0.5),
            }),
        );
        let ball = Entity::new(1, 0);
        spawn(
            &mut world,
            ball,
            &RigidBody2D::dynamic(),
            PhysicsPose2D::from_position(Point2::new(0.0, 0.5)),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );

        for _ in 0..30 {
            world.step();
        }

        let contacts = world.debug_contacts();
        assert!(!contacts.is_empty(), "a resting ball must report contacts");

        let contact = contacts[0];
        assert!(contact.entity_a == ball || contact.entity_b == ball);
        assert!(
            contact.depth.abs() < 0.5,
            "unexpected depth {}",
            contact.depth
        );
        assert!(
            (contact.point.y - 0.0).abs() < 0.1,
            "unexpected contact height: {}",
            contact.point.y
        );
        assert!(
            (contact.normal.magnitude() - 1.0).abs() < 1e-3,
            "normal must be unit length"
        );
    }

    #[test]
    fn separated_bodies_report_no_contacts() {
        let mut world = gravity_world();
        spawn(
            &mut world,
            Entity::new(0, 0),
            &RigidBody2D::fixed(),
            PhysicsPose2D::from_position(Point2::new(0.0, -0.5)),
            Collider2D::new(ColliderShape::Cuboid {
                half_extents: Vector2::new(5.0, 0.5),
            }),
        );
        spawn(
            &mut world,
            Entity::new(1, 0),
            &RigidBody2D::fixed(),
            PhysicsPose2D::from_position(Point2::new(0.0, 4.0)),
            Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
        );

        world.step();
        assert!(world.debug_contacts().is_empty());
    }

    #[test]
    fn snapshots_are_ordered_by_entity() {
        let mut world = gravity_world();
        for index in [3usize, 1, 2] {
            spawn(
                &mut world,
                Entity::new(index, 0),
                &RigidBody2D::fixed(),
                PhysicsPose2D::default(),
                Collider2D::new(ColliderShape::Ball { radius: 0.5 }),
            );
        }

        let entities: Vec<_> = world
            .debug_colliders()
            .iter()
            .map(|collider| collider.entity.index)
            .collect();
        assert_eq!(entities, vec![1, 2, 3]);
    }
}
