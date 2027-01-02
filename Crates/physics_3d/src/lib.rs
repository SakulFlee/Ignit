//! # Ignit Physics 3D
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/physics/3d.html>
//!
//!
//! The Rapier 3D backend for Ignit.
//!
//! This crate is the *only* place where `rapier3d` types are allowed to appear.
//! Everything the engine and gameplay code touches is defined in
//! [`ignit_physics`] or in ECS components, so upgrading the backend cannot leak
//! into user code.
//!
//! World-3D uses **+Y up** and metres, matching the rest of the engine and the
//! glTF convention.
//!
//! ## Frame contract
//!
//! 1. **Register** — every entity with a [`RigidBody3D`] and `Position`/`Rotation`
//!    gets a backend body plus its [`Collider3D`].
//! 2. **Prepare** — [`TeleportRequest3D`] (consumed), [`KinematicTarget3D`], and
//!    [`Velocity3D`] are applied.
//! 3. **Step** — the fixed-step clock decides how many substeps to run.
//! 4. **Writeback** — confirmed poses go into [`PhysicsPose3DComponent`], and the
//!    interpolated pose is written to `Position`/`Rotation` for rendering.
//!    Entities with `ModelInstances` also get their selected instance updated
//!    and `ModelDirty` set when the pose changed.
//! 5. **Publish** — collision and contact events are drained once per frame into
//!    [`Events<CollisionEvent3D>`](ignit_ecs::Events) and
//!    [`Events<ContactEvent3D>`](ignit_ecs::Events), with collider handles
//!    already resolved to entities.
//!
//! ## Key types
//!
//! - [`PhysicsWorld3D`] owns the Rapier world: bodies, colliders, the
//!   fixed-step clock, queries, and debug snapshots. [`PhysicsModule3D`]
//!   installs it as an ECS resource together with the diagnostics resource and
//!   the [`PhysicsSystem3D`] frame system.
//! - [`RigidBody3D`], [`Collider3D`], and [`ColliderShape3D`] register bodies and
//!   shapes. Gameplay drives them through [`Velocity3D`],
//!   [`TeleportRequest3D`], [`KinematicTarget3D`],
//!   [`CharacterController3D`], [`JumpRequest3D`], and
//!   [`PhysicsPose3DComponent`]; physics publishes [`CharacterState3D`].
//! - Queries ([`Hit3D`], [`PointProjection3D`], [`Intersection3D`]) take
//!   geometry plus a `QueryFilter` and return ECS entities.
//! - Collision and contact events are published into ECS
//!   [`Events<CollisionEvent3D>`](ignit_ecs::Events) and
//!   [`Events<ContactEvent3D>`](ignit_ecs::Events).
//! - [`PhysicsDebug3D`] and [`PhysicsDebugSettings3D`] provide the optional
//!   debug overlay; it fills `DebugLineSegments` for the debug renderer.
//!   [`PhysicsAudioOcclusion`] raycasts listener-to-source visibility and writes
//!   an audio occlusion factor.
//!
//! ## Example
//!
//! ```
//! use cgmath::{Point3, Vector3};
//! use ignit_ecs::Entity;
//! use ignit_physics::{PhysicsPose3D, QueryFilter};
//! use ignit_physics_3d::{Collider3D, ColliderShape3D, PhysicsWorld3D, RigidBody3D};
//!
//! let mut world = PhysicsWorld3D::new();
//! let entity = Entity::new(1, 0);
//! world
//!     .insert_body(
//!         entity,
//!         &RigidBody3D::fixed(),
//!         PhysicsPose3D::from_position(Point3::new(0.0, 0.0, 0.0)),
//!     )
//!     .expect("new entity");
//! world.attach_collider(
//!     entity,
//!     &Collider3D::new(ColliderShape3D::cuboid(Vector3::new(1.0, 1.0, 1.0))),
//! );
//! world.step();
//!
//! let hit = world
//!     .cast_ray(
//!         Point3::new(-5.0, 0.0, 0.0),
//!         Vector3::new(1.0, 0.0, 0.0),
//!         10.0,
//!         &QueryFilter::new(),
//!     )
//!     .expect("ray hits the box");
//! assert_eq!(hit.entity, entity);
//! ```
//!
//! [`RigidBody3D`]: crate::components::RigidBody3D
//! [`Collider3D`]: crate::components::Collider3D
//! [`TeleportRequest3D`]: crate::components::TeleportRequest3D
//! [`KinematicTarget3D`]: crate::components::KinematicTarget3D
//! [`Velocity3D`]: crate::components::Velocity3D
//! [`PhysicsPose3DComponent`]: crate::components::PhysicsPose3DComponent

pub mod audio_occlusion;
pub mod components;
pub mod convert;
pub mod debug;
pub mod events;
pub mod module;
pub mod queries;
pub mod world;

pub use audio_occlusion::PhysicsAudioOcclusion;
pub use components::{
    AutoStep3D, CharacterController3D, CharacterState3D, Collider3D, ColliderShape3D,
    CombineRule3D, JumpRequest3D, KinematicTarget3D, PhysicsMaterial3D, PhysicsPose3DComponent,
    RigidBody3D, TeleportRequest3D, Velocity3D,
};
pub use debug::{PhysicsDebug3D, PhysicsDebugSettings3D, PhysicsDebugToggle3D};
pub use events::{CollisionEvent3D, ContactEvent3D};
pub use module::{PhysicsModule3D, PhysicsPaused3D, PhysicsSystem3D};
pub use queries::{Hit3D, Intersection3D, PointProjection3D};
pub use world::{DebugBody3D, DebugCollider3D, DebugContact3D, PhysicsWorld3D};

pub use rapier3d;

/// The exact Rapier release this backend is pinned to.
pub const RAPIER_VERSION: &str = "0.36.1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapier_is_pinned_to_an_exact_release() {
        assert_eq!(RAPIER_VERSION.split('.').count(), 3);
    }

    #[test]
    fn rapier_types_are_available_through_the_backend() {
        let world = rapier3d::pipeline::PhysicsPipeline::new();
        drop(world);
    }
}
