//! # Ignit Physics 3D
//!
//! The Rapier 3D backend for Ignit.
//!
//! This crate is the *only* place where `rapier3d` types are allowed to appear.
//! Everything the engine and gameplay code touches is defined in
//! [`ignit_physics`] or in the ECS bridge, so swapping or upgrading the backend
//! cannot leak into user code.
//!
//! World-3D uses **+Y up** and metres, matching the rest of the engine and the
//! glTF convention.

pub use rapier3d;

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
        let world = rapier3d::pipeline::PhysicsPipeline::new();
        drop(world);
    }
}
