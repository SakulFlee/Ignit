//! Conversion between engine types and Rapier's boundary types.
//!
//! Rapier 0.36 exposes its own `Vector` and `Rotation` types rather than the
//! engine's cgmath types. Every crossing goes through this module so the rest
//! of the backend never has to remember axis or quaternion conventions.

use cgmath::{Point3, Quaternion, Vector3};
use ignit_physics::PhysicsPose3D;
use rapier3d::prelude::{Pose, Rotation, Vector};

/// Converts an engine point into a Rapier translation.
pub fn to_rapier_point(point: Point3<f32>) -> Vector {
    Vector::new(point.x, point.y, point.z)
}

/// Converts a Rapier translation into an engine point.
pub fn from_rapier_point(vector: Vector) -> Point3<f32> {
    Point3::new(vector.x, vector.y, vector.z)
}

/// Converts an engine direction into a Rapier vector.
pub fn to_rapier_vector(vector: Vector3<f32>) -> Vector {
    Vector::new(vector.x, vector.y, vector.z)
}

/// Converts a Rapier vector into an engine direction.
pub fn from_rapier_vector(vector: Vector) -> Vector3<f32> {
    Vector3::new(vector.x, vector.y, vector.z)
}

/// Converts an engine quaternion into a Rapier rotation.
pub fn to_rapier_rotation(rotation: Quaternion<f32>) -> Rotation {
    Rotation::from_xyzw(rotation.v.x, rotation.v.y, rotation.v.z, rotation.s)
}

/// Converts a Rapier rotation into an engine quaternion.
pub fn from_rapier_rotation(rotation: Rotation) -> Quaternion<f32> {
    Quaternion::new(rotation.w, rotation.x, rotation.y, rotation.z)
}

/// Converts an engine pose into a Rapier pose.
pub fn to_rapier_pose(pose: PhysicsPose3D) -> Pose {
    Pose::from_parts(
        to_rapier_point(pose.position),
        to_rapier_rotation(pose.rotation),
    )
}

/// Converts a Rapier pose into an engine pose.
pub fn from_rapier_pose(pose: &Pose) -> PhysicsPose3D {
    PhysicsPose3D::new(
        from_rapier_point(pose.translation),
        from_rapier_rotation(pose.rotation),
    )
}

/// Converts a scale or half extent into a Rapier vector.
pub fn to_rapier_scale(scale: Vector3<f32>) -> Vector {
    to_rapier_vector(scale)
}

/// Converts a Rapier vector into a scale or half extent.
pub fn from_rapier_scale(vector: Vector) -> Vector3<f32> {
    from_rapier_vector(vector)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{InnerSpace, Rad, Rotation3};
    use std::f32::consts::FRAC_PI_2;

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "expected {b}, got {a}");
    }

    #[test]
    fn points_and_vectors_round_trip() {
        let point = Point3::new(1.5, -2.25, 3.75);
        assert_eq!(from_rapier_point(to_rapier_point(point)), point);

        let vector = Vector3::new(-3.0, 0.5, 8.0);
        assert_eq!(from_rapier_vector(to_rapier_vector(vector)), vector);
        assert_eq!(from_rapier_scale(to_rapier_scale(vector)), vector);
    }

    #[test]
    fn rotations_round_trip() {
        let axis = Vector3::new(0.3, 1.0, -0.4).normalize();
        let rotation = Quaternion::from_axis_angle(axis, Rad(0.73));
        let back = from_rapier_rotation(to_rapier_rotation(rotation));

        assert_close(back.s, rotation.s);
        assert_close(back.v.x, rotation.v.x);
        assert_close(back.v.y, rotation.v.y);
        assert_close(back.v.z, rotation.v.z);
    }

    #[test]
    fn poses_round_trip() {
        let rotation = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(FRAC_PI_2));
        let pose = PhysicsPose3D::new(Point3::new(4.0, -1.0, 2.0), rotation);
        let rapier = to_rapier_pose(pose);
        let back = from_rapier_pose(&rapier);

        assert_close(back.position.x, pose.position.x);
        assert_close(back.position.z, pose.position.z);
        assert_close(back.rotation.s, pose.rotation.s);
        assert_close(back.rotation.v.y, pose.rotation.v.y);
    }
}
