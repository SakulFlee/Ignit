//! # Ignit Physics 2D
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/physics/2d.html>
//!
//!
//! The Rapier 2D backend for Ignit.
//!
//! This crate is the *only* place where `rapier2d` types are allowed to appear.
//! Everything the engine and gameplay code touches is defined in
//! [`ignit_physics`] or in ECS components, so upgrading the backend cannot leak
//! into user code.
//!
//! World-2D uses **+Y up** and metres, matching [`ignit_2d`]. UI space stays
//! Y-down and in logical pixels; the conversion between the two happens in the
//! camera and cursor helpers, never here.
//!
//! ## Frame contract
//!
//! 1. **Register** — every entity with a [`RigidBody2D`] gets a backend body at
//!    its `Transform2D`, plus a collider from [`Collider2D`] or, failing that,
//!    from its rendered [`Shape2D`](ignit_ecs_bridge::Shape2D).
//! 2. **Prepare** — [`CharacterController2D`] settings, [`JumpRequest2D`]
//!    (consumed by a step), [`TeleportRequest2D`] (consumed),
//!    [`KinematicTarget2D`], and [`Velocity2D`] are applied.
//! 3. **Step** — the fixed-step clock decides how many substeps to run.
//!    Characters resolve their movement before each solver step.
//! 4. **Writeback** — confirmed poses go into [`PhysicsPose2DComponent`], the
//!    interpolated pose is written to `Transform2D` for rendering, and
//!    [`CharacterState2D`] carries the controller's grounded state.
//! 5. **Publish** — collision and contact events are drained once per frame into
//!    [`Events<CollisionEvent2D>`](ignit_ecs::Events) and
//!    [`Events<ContactEvent2D>`](ignit_ecs::Events), with collider handles
//!    already resolved to entities.
//!
//! Dynamic bodies are never moved by editing `Transform2D`; use
//! [`TeleportRequest2D`].
//!
//! Scene queries ([`PhysicsWorld2D::cast_ray`],
//! [`PhysicsWorld2D::cast_shape`], [`PhysicsWorld2D::project_point`],
//! [`PhysicsWorld2D::intersections_with_shape`], and
//! [`PhysicsWorld2D::intersections_with_point`]) return ECS entities and read
//! the world as of the last completed step, because Rapier rebuilds its broad
//! phase while stepping.
//!
//! [`PhysicsDebug2D`] draws collider outlines, body axes, and contact points
//! from [`PhysicsWorld2D::debug_colliders`],
//! [`PhysicsWorld2D::debug_bodies`], and [`PhysicsWorld2D::debug_contacts`].
//! It is opt-in and off by default; [`PhysicsDebugSettings2D::enabled`] or the
//! toggle key turns it on.
//!
//! ## Key types
//!
//! - [`PhysicsWorld2D`] owns the Rapier world: bodies, colliders, the
//!   fixed-step clock, queries, and debug snapshots. [`PhysicsModule2D`]
//!   installs it as an ECS resource together with the diagnostics resource and
//!   the [`PhysicsSystem2D`] frame system.
//! - [`RigidBody2D`] and [`Collider2D`] register bodies and shapes. Gameplay
//!   drives them through [`Velocity2D`], [`TeleportRequest2D`],
//!   [`KinematicTarget2D`], [`CharacterController2D`], [`JumpRequest2D`], and
//!   [`PhysicsPose2DComponent`]; physics publishes [`CharacterState2D`] and the
//!   interpolated `Transform2D`.
//! - Queries ([`Hit2D`], [`PointProjection2D`], [`Intersection2D`]) take
//!   geometry plus a `QueryFilter` and return ECS entities.
//! - Collision and contact events are published into ECS
//!   [`Events<CollisionEvent2D>`](ignit_ecs::Events) and
//!   [`Events<ContactEvent2D>`](ignit_ecs::Events).
//! - [`PhysicsDebug2D`] and [`PhysicsDebugSettings2D`] provide the optional
//!   debug overlay and its runtime settings.
//! - The [`scene_2d`] module converts serializable 2D scene physics
//!   declarations to and from [`RigidBody2D`], [`Collider2D`], and
//!   [`PhysicsModule2D`] settings without exposing Rapier outside this crate.
//!
//! ## Example
//!
//! ```
//! use cgmath::{Point2, Vector2};
//! use ignit_2d::ColliderShape;
//! use ignit_ecs::Entity;
//! use ignit_physics::{PhysicsPose2D, QueryFilter};
//! use ignit_physics_2d::{Collider2D, PhysicsWorld2D, RigidBody2D};
//!
//! let mut world = PhysicsWorld2D::new();
//! let entity = Entity::new(1, 0);
//! world
//!     .insert_body(
//!         entity,
//!         &RigidBody2D::fixed(),
//!         PhysicsPose2D::from_position(Point2::new(0.0, 0.0)),
//!     )
//!     .expect("new entity");
//! world.attach_collider(
//!     entity,
//!     &Collider2D::new(ColliderShape::Cuboid {
//!         half_extents: Vector2::new(1.0, 1.0),
//!     }),
//! );
//! world.step();
//!
//! let hit = world
//!     .cast_ray(
//!         Point2::new(-5.0, 0.0),
//!         Vector2::new(1.0, 0.0),
//!         10.0,
//!         &QueryFilter::new(),
//!     )
//!     .expect("ray hits the box");
//! assert_eq!(hit.entity, entity);
//! ```
//!
//! [`RigidBody2D`]: crate::components::RigidBody2D
//! [`Collider2D`]: crate::components::Collider2D
//! [`TeleportRequest2D`]: crate::components::TeleportRequest2D
//! [`KinematicTarget2D`]: crate::components::KinematicTarget2D
//! [`Velocity2D`]: crate::components::Velocity2D
//! [`CharacterController2D`]: crate::components::CharacterController2D
//! [`CharacterState2D`]: crate::components::CharacterState2D
//! [`JumpRequest2D`]: crate::components::JumpRequest2D
//! [`PhysicsPose2DComponent`]: crate::components::PhysicsPose2DComponent

pub mod components;
pub mod convert;
pub mod debug;
pub mod events;
pub mod module;
pub mod queries;
pub mod scene_2d;
pub mod world;

pub use components::{
    AutoStep2D, CharacterController2D, CharacterState2D, Collider2D, JumpRequest2D,
    KinematicTarget2D, PhysicsPose2DComponent, RigidBody2D, TeleportRequest2D, Velocity2D,
};
pub use debug::{PhysicsDebug2D, PhysicsDebugSettings2D, PhysicsDebugToggle2D};
pub use events::{CollisionEvent2D, ContactEvent2D};
pub use module::{PhysicsModule2D, PhysicsSystem2D};
pub use queries::{Hit2D, Intersection2D, PointProjection2D};
pub use scene_2d::{
    scene_2d_motion_from_body_kind, scene_2d_physics_from_components, scene_2d_shape_collider,
};
pub use world::{
    DEFAULT_PIXELS_PER_METER, DebugBody2D, DebugCollider2D, DebugContact2D, PhysicsWorld2D,
};

pub use rapier2d;

/// The exact Rapier release this backend is pinned to.
///
/// Rapier has broken between minor versions before, so the workspace pins an
/// exact version instead of a caret range.
pub const RAPIER_VERSION: &str = "0.36.1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapier_is_pinned_to_an_exact_release() {
        assert_eq!(RAPIER_VERSION.split('.').count(), 3);
        assert!(!RAPIER_VERSION.contains('^'));
        assert!(!RAPIER_VERSION.contains('*'));
    }

    #[test]
    fn rapier_types_are_available_through_the_backend() {
        let world = rapier2d::pipeline::PhysicsPipeline::new();
        drop(world);
    }
}
