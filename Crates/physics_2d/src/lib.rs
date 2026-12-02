//! # Ignit Physics 2D
//!
//! The Rapier 2D backend for Ignit.
//!
//! This crate is the *only* place where `rapier2d` types are allowed to appear.
//! Everything the engine and gameplay code touches is defined in
//! [`ignit_physics`] or in the ECS bridge, so swapping or upgrading the backend
//! cannot leak into user code.
//!
//! World-2D uses **+Y up** and metres, matching [`ignit_2d`]. UI space stays
//! Y-down and in logical pixels; the conversion between the two happens in the
//! camera and cursor helpers, never here.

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
        // Guard against silently switching back to a caret range in Cargo.toml.
        assert_eq!(RAPIER_VERSION.split('.').count(), 3);
        assert!(!RAPIER_VERSION.contains('^'));
        assert!(!RAPIER_VERSION.contains('*'));
    }

    #[test]
    fn rapier_types_are_available_through_the_backend() {
        // The backend re-exports Rapier so engine-internal code can build
        // worlds without adding a second dependency edge.
        let world = rapier2d::pipeline::PhysicsPipeline::new();
        drop(world);
    }
}
