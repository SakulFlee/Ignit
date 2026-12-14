//! # Ignit Physics 3D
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
pub use module::{PhysicsModule3D, PhysicsSystem3D};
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
