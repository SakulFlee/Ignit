use cgmath::{InnerSpace, Matrix3, Matrix4, Quaternion, SquareMatrix, Vector3, Zero};

/// A 3D transform: translation, rotation quaternion, and scale.
///
/// Transforms are composed in scale, rotation, translation order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// World/local translation.
    pub position: Vector3<f32>,
    /// Rotation quaternion.
    pub rotation: Quaternion<f32>,
    /// Per-axis scale.
    pub scale: Vector3<f32>,
}

impl Transform {
    /// Creates a transform from translation, rotation, and scale components.
    pub fn new(position: Vector3<f32>, rotation: Quaternion<f32>, scale: Vector3<f32>) -> Self {
        Self {
            position,
            rotation,
            scale,
        }
    }

    /// The neutral transform: no translation, no rotation, unit scale.
    pub fn identity() -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
            scale: Vector3::new(1.0, 1.0, 1.0),
        }
    }

    /// Creates a transform containing a translation and zero rotation/scale.
    pub fn only_position(position: Vector3<f32>) -> Self {
        Self {
            position,
            rotation: Quaternion::zero(),
            scale: Vector3::zero(),
        }
    }

    /// Creates a transform containing a rotation and zero translation/scale.
    pub fn only_rotation(rotation: Quaternion<f32>) -> Self {
        Self {
            position: Vector3::zero(),
            rotation,
            scale: Vector3::zero(),
        }
    }

    /// Creates a transform containing a scale and zero translation/rotation.
    pub fn only_scale(scale: Vector3<f32>) -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::zero(),
            scale,
        }
    }

    /// Creates a transform with zero translation, rotation, and scale.
    pub fn zero() -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::zero(),
            scale: Vector3::zero(),
        }
    }

    /// Adds another transform's position, rotation, and scale component-wise.
    pub fn apply_transform(&mut self, transform: Transform) {
        self.apply_position(transform.position);
        self.apply_rotation(transform.rotation);
        self.apply_scale(transform.scale);
    }

    /// Returns the translation component.
    pub fn position(&self) -> Vector3<f32> {
        self.position
    }

    /// Replaces the translation component.
    pub fn set_position(&mut self, new_position: Vector3<f32>) {
        self.position = new_position;
    }

    /// Adds `other_position` to the translation component.
    pub fn apply_position(&mut self, other_position: Vector3<f32>) {
        self.position += other_position;
    }

    /// Returns the rotation component.
    pub fn rotation(&self) -> Quaternion<f32> {
        self.rotation
    }

    /// Replaces the rotation component.
    pub fn set_rotation(&mut self, new_rotation: Quaternion<f32>) {
        self.rotation = new_rotation;
    }

    /// Adds `other_rotation` to the rotation component.
    pub fn apply_rotation(&mut self, other_rotation: Quaternion<f32>) {
        self.rotation += other_rotation;
    }

    /// Returns the scale component.
    pub fn scale(&self) -> Vector3<f32> {
        self.scale
    }

    /// Replaces the scale component.
    pub fn set_scale(&mut self, new_scale: Vector3<f32>) {
        self.scale = new_scale;
    }

    /// Adds `other_scale` to the scale component.
    pub fn apply_scale(&mut self, other_scale: Vector3<f32>) {
        self.scale += other_scale;
    }

    /// Convert this transform into a 4x4 transformation matrix
    /// suitable for use in shader uniforms.
    ///
    /// The matrix is computed as `translation * rotation * scale`
    /// (applied in SRT order — scale first, then rotate, then translate).
    pub fn to_matrix(&self) -> Matrix4<f32> {
        let t = Matrix4::from_translation(self.position);
        let r = Matrix4::from(self.rotation);
        let s = Matrix4::from_nonuniform_scale(self.scale.x, self.scale.y, self.scale.z);
        t * r * s
    }

    /// Transforms a local-space point into the space described by this
    /// transform.
    pub fn transform_point(&self, point: Vector3<f32>) -> Vector3<f32> {
        let scaled = Vector3::new(
            point.x * self.scale.x,
            point.y * self.scale.y,
            point.z * self.scale.z,
        );
        self.rotation * scaled + self.position
    }

    /// Rotates and scales a direction vector from local space into the space
    /// described by this transform, without applying translation.
    pub fn transform_vector(&self, vector: Vector3<f32>) -> Vector3<f32> {
        self.rotation
            * Vector3::new(
                vector.x * self.scale.x,
                vector.y * self.scale.y,
                vector.z * self.scale.z,
            )
    }

    /// Composes two transforms, applying `child` first and then `self`.
    ///
    /// The result is equivalent to `self.to_matrix() * child.to_matrix()`.
    pub fn compose(&self, child: &Transform) -> Transform {
        Transform::from_matrix(self.to_matrix() * child.to_matrix())
    }

    /// Decomposes an affine matrix back into translation, rotation, and scale.
    ///
    /// The matrix is assumed to be `translation * rotation * scale`, matching
    /// [`Self::to_matrix`]. A negative determinant is folded into the X scale,
    /// and degenerate axes fall back to a unit scale so the rotation stays
    /// finite.
    pub fn from_matrix(matrix: Matrix4<f32>) -> Self {
        let position = Vector3::new(matrix.w.x, matrix.w.y, matrix.w.z);

        let mut x = Vector3::new(matrix.x.x, matrix.x.y, matrix.x.z);
        let y = Vector3::new(matrix.y.x, matrix.y.y, matrix.y.z);
        let z = Vector3::new(matrix.z.x, matrix.z.y, matrix.z.z);

        let mut scale = Vector3::new(x.magnitude(), y.magnitude(), z.magnitude());
        x /= if scale.x > f32::EPSILON { scale.x } else { 1.0 };
        let y = y / if scale.y > f32::EPSILON { scale.y } else { 1.0 };
        let z = z / if scale.z > f32::EPSILON { scale.z } else { 1.0 };

        let mut basis = Matrix3::from_cols(x, y, z);
        if basis.determinant() < 0.0 {
            basis.x = -basis.x;
            scale.x = -scale.x;
        }

        Self {
            position,
            rotation: Quaternion::from(basis).normalize(),
            scale,
        }
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::zero(),
            scale: Vector3::new(1.0, 1.0, 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{Deg, Rad, Rotation3};

    fn assert_relative_eq(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "expected {b}, got {a}");
    }

    #[test]
    fn matrix_round_trip_preserves_translation_rotation_and_scale() {
        let transform = Transform::new(
            Vector3::new(1.5, -2.0, 3.25),
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad::from(Deg(37.0))),
            Vector3::new(2.0, 0.5, 3.0),
        );

        let decomposed = Transform::from_matrix(transform.to_matrix());

        assert_relative_eq(decomposed.position.x, transform.position.x);
        assert_relative_eq(decomposed.position.y, transform.position.y);
        assert_relative_eq(decomposed.position.z, transform.position.z);
        assert_relative_eq(decomposed.scale.x, transform.scale.x);
        assert_relative_eq(decomposed.scale.y, transform.scale.y);
        assert_relative_eq(decomposed.scale.z, transform.scale.z);

        // Compare by applying both rotations to the same vector: quaternions
        // are double covers, so `q` and `-q` describe the same rotation.
        let probe = Vector3::new(0.3, -0.7, 1.1);
        let expected = transform.rotation * probe;
        let actual = decomposed.rotation * probe;
        assert_relative_eq(actual.x, expected.x);
        assert_relative_eq(actual.y, expected.y);
        assert_relative_eq(actual.z, expected.z);
    }

    #[test]
    fn compose_applies_child_before_parent() {
        let parent = Transform::new(
            Vector3::new(10.0, 0.0, 0.0),
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad::from(Deg(90.0))),
            Vector3::new(2.0, 2.0, 2.0),
        );
        let child = Transform::new(
            Vector3::new(1.0, 0.0, 0.0),
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(1.0, 1.0, 1.0),
        );

        let composed = parent.compose(&child);
        let point = Vector3::new(1.0, 2.0, 3.0);
        let expected = parent.to_matrix() * (child.to_matrix() * point.extend(1.0));
        let actual = composed.transform_point(point);

        assert_relative_eq(actual.x, expected.x);
        assert_relative_eq(actual.y, expected.y);
        assert_relative_eq(actual.z, expected.z);
    }

    #[test]
    fn matrix_decomposition_keeps_negative_scale_in_x() {
        let transform = Transform::new(
            Vector3::new(-4.0, 1.0, 2.0),
            Quaternion::from_axis_angle(Vector3::unit_z(), Rad::from(Deg(-20.0))),
            Vector3::new(-1.0, 2.0, 0.5),
        );

        let decomposed = Transform::from_matrix(transform.to_matrix());

        assert_relative_eq(decomposed.scale.x, -1.0);
        assert_relative_eq(decomposed.scale.y, 2.0);
        assert_relative_eq(decomposed.scale.z, 0.5);

        let probe = Vector3::new(1.0, 0.0, 0.0);
        let expected = transform.rotation * probe;
        let actual = decomposed.rotation * probe;
        assert_relative_eq(actual.x, expected.x);
        assert_relative_eq(actual.y, expected.y);
        assert_relative_eq(actual.z, expected.z);
    }

    #[test]
    fn identity_matrix_decomposes_to_identity() {
        let decomposed = Transform::from_matrix(Matrix4::identity());

        assert_eq!(decomposed.position, Vector3::zero());
        assert_eq!(decomposed.scale, Vector3::new(1.0, 1.0, 1.0));
        let probe = Vector3::new(1.0, 2.0, 3.0);
        assert_eq!(decomposed.rotation * probe, probe);
    }
}
