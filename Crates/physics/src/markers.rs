//! Backend-agnostic collider markers for optional editor/source overlays.
//!
//! Backends can mirror their current collider poses and shapes into
//! [`PhysicsSourceMarkers3D`] when an editor inserts that resource. The
//! foundation types stay free of backend and ECS dependencies so physics
//! remains opt-in and Rapier never leaks out of the backend crates.

use cgmath::{Point3, Vector3};

use crate::{BodyKind, PhysicsPose3D};

/// A collider shape for source-marker visualization.
#[derive(Debug, Clone, PartialEq)]
pub enum PhysicsMarkerShape3D {
    /// Axis-aligned box in the collider's local frame.
    Cuboid {
        /// Half extents along the local X, Y, and Z axes.
        half_extents: Vector3<f32>,
    },
    /// Sphere.
    Ball {
        /// Sphere radius in metres.
        radius: f32,
    },
    /// Capsule aligned with +Y.
    Capsule {
        /// Half length of the central segment, excluding spherical caps.
        half_height: f32,
        /// Capsule radius in metres.
        radius: f32,
    },
    /// Convex hull in the collider's local frame.
    ConvexPolygon {
        /// Hull vertices in local space.
        points: Vec<Point3<f32>>,
    },
}

/// One collider marker published by a physics backend.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicsMarker3D {
    /// World-space pose of the collider.
    pub pose: PhysicsPose3D,
    /// Collider shape at [`pose`](Self::pose).
    pub shape: PhysicsMarkerShape3D,
    /// Owning body kind.
    pub kind: BodyKind,
    /// Whether the collider is a sensor.
    pub sensor: bool,
    /// Whether the owning body is asleep.
    pub sleeping: bool,
}

/// Current collider markers populated by the active physics backend.
///
/// An editor inserts an empty resource; the backend fills it each frame while
/// the resource exists. Games that do not use an editor never allocate it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhysicsSourceMarkers3D(pub Vec<PhysicsMarker3D>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_resource_defaults_to_empty() {
        let markers = PhysicsSourceMarkers3D::default();
        assert!(markers.0.is_empty());
    }
}
