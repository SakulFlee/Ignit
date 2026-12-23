//! # Ignit Physics
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/physics/>
//!
//!
//! Backend-agnostic foundation shared by the 2D and 3D physics backends.
//!
//! This crate deliberately has **no Rapier dependency**. It defines the stable
//! public surface that both backends agree on:
//!
//! - [`fixed_step`] — a fixed-timestep accumulator with interpolation alpha
//! - [`handles`] — entity-to-handle registration with stale-handle safety
//! - [`pose`] — pose ownership, previous/current history, and interpolation
//! - [`layers`] — collision membership and filter masks
//! - [`events`] — collision and contact event payloads
//! - [`queries`] — query filters and hits
//! - [`diagnostics`] — frame counts, timings, and solver workload
//! - [`debug`] — a runtime-switchable debug line collector
//! - [`spring_bone`] — synthetic secondary-motion chains for VRM-style rigs
//!
//! ## Dependency direction
//!
//! ```text
//! ignit_physics        (this crate: types only, no engine or backend deps)
//!   ^          ^
//!   |          |
//! ignit_physics_2d  ignit_physics_3d      (Rapier 2D / 3D backends)
//!   ^          ^
//!   |          |
//! ignit (facade, behind the physics2d / physics3d features)
//! ```
//!
//! Backends depend on this crate, the facade optionally depends on the
//! backends, and this crate never depends on either. Rapier types stay inside
//! the backend crates.
//!
//! ```
//! use ignit_physics::{CollisionLayers, FixedStep};
//!
//! let player = CollisionLayers::new(0b0001, 0b0010);
//! let walls = CollisionLayers::new(0b0010, 0b0001);
//! assert!(player.interacts_with(&walls));
//!
//! let mut clock = FixedStep::new(60.0);
//! assert_eq!(clock.advance(1.0 / 30.0), 2);
//! ```

pub mod debug;
pub mod debug_settings;
pub mod diagnostics;
pub mod events;
pub mod fixed_step;
pub mod handles;
pub mod layers;
pub mod markers;
pub mod pose;
pub mod queries;
pub mod spring_bone;

pub use debug::{DebugLine2D, DebugLine3D, DebugLines};
pub use debug_settings::{PhysicsDebugSettings2D, PhysicsDebugSettings3D};
pub use diagnostics::{
    PhysicsDiagnostics, PhysicsDiagnostics2D, PhysicsDiagnostics3D, PhysicsStageTimings,
    PhysicsTimingHistory, PhysicsTimingMetric, PhysicsTimingSample,
};
pub use events::{CollisionPhase, PhysicsCollisionEvent, PhysicsContactEvent};
pub use fixed_step::FixedStep;
pub use handles::{HandleRegistry, PhysicsHandle};
pub use layers::CollisionLayers;
pub use markers::{PhysicsMarker3D, PhysicsMarkerShape3D, PhysicsSourceMarkers3D};
pub use pose::{BodyKind, Interpolate, PhysicsPose2D, PhysicsPose3D, PoseHistory, PoseOwnership};
pub use queries::{QueryFilter, QueryHit};
pub use spring_bone::{SpringBoneChain, SpringBoneCollider, SpringBoneJoint};
