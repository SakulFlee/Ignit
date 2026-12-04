//! Conversion between engine types and Rapier's boundary types.
//!
//! Rapier 0.36 exposes its own `Vector` and `Pose` types rather than the engine's
//! cgmath types. Every crossing goes through this module so the rest of the
//! backend never has to remember axis or angle conventions.

use cgmath::{Point2, Vector2};
use ignit_physics::PhysicsPose2D;
use rapier2d::prelude::{Pose, Rotation, Vector};

/// Converts an engine point into a Rapier translation.
pub fn to_rapier_point(point: Point2<f32>) -> Vector {
    Vector::new(point.x, point.y)
}

/// Converts a Rapier translation into an engine point.
pub fn from_rapier_point(vector: Vector) -> Point2<f32> {
    Point2::new(vector.x, vector.y)
}

/// Converts an engine direction into a Rapier vector.
pub fn to_rapier_vector(vector: Vector2<f32>) -> Vector {
    Vector::new(vector.x, vector.y)
}

/// Converts a Rapier vector into an engine direction.
pub fn from_rapier_vector(vector: Vector) -> Vector2<f32> {
    Vector2::new(vector.x, vector.y)
}

/// Converts a counter-clockwise angle in radians into a Rapier rotation.
pub fn to_rapier_rotation(angle: f32) -> Rotation {
    Rotation::new(angle)
}

/// Converts a Rapier rotation into a counter-clockwise angle in radians.
pub fn from_rapier_rotation(rotation: Rotation) -> f32 {
    rotation.angle()
}

/// Converts an engine pose into a Rapier pose.
pub fn to_rapier_pose(pose: PhysicsPose2D) -> Pose {
    // `Pose::new` takes an angle; `from_parts` takes the `Rot2` directly.
    Pose::new(to_rapier_point(pose.position), pose.rotation)
}

/// Converts a Rapier pose into an engine pose.
pub fn from_rapier_pose(pose: &Pose) -> PhysicsPose2D {
    PhysicsPose2D::new(
        from_rapier_point(pose.translation),
        from_rapier_rotation(pose.rotation),
    )
}

/// Converts half extents or a scale into a Rapier vector.
pub fn to_rapier_extents(extents: Vector2<f32>) -> Vector {
    to_rapier_vector(extents)
}

/// Converts a Rapier vector into half extents or a scale.
pub fn from_rapier_extents(vector: Vector) -> Vector2<f32> {
    from_rapier_vector(vector)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "expected {b}, got {a}");
    }

    #[test]
    fn points_and_vectors_round_trip() {
        let point = Point2::new(1.5, -2.25);
        assert_eq!(from_rapier_point(to_rapier_point(point)), point);

        let vector = Vector2::new(-3.0, 0.5);
        assert_eq!(from_rapier_vector(to_rapier_vector(vector)), vector);
        assert_eq!(from_rapier_extents(to_rapier_extents(vector)), vector);
    }

    #[test]
    fn angles_round_trip() {
        for angle in [0.0, 0.25, FRAC_PI_2, PI, -PI / 3.0, 7.0] {
            let round_trip = from_rapier_rotation(to_rapier_rotation(angle));
            // Rapier can wrap the angle into the shortest range.
            let delta = (round_trip - angle).sin().abs();
            assert!(delta < 1e-5, "angle {angle} became {round_trip}");
        }
    }

    #[test]
    fn poses_round_trip() {
        let pose = PhysicsPose2D::new(Point2::new(4.0, -1.0), 0.75);
        let rapier = to_rapier_pose(pose);
        let back = from_rapier_pose(&rapier);

        assert_close(back.position.x, pose.position.x);
        assert_close(back.position.y, pose.position.y);
        assert_close(back.rotation, pose.rotation);
    }
}
