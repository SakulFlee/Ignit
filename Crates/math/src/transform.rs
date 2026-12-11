use cgmath::{InnerSpace, Matrix3, Matrix4, Quaternion, SquareMatrix, Vector3, Zero};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub position: Vector3<f32>,
    pub rotation: Quaternion<f32>,
    pub scale: Vector3<f32>,
}

impl Transform {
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

    pub fn only_position(position: Vector3<f32>) -> Self {
        Self {
            position,
            rotation: Quaternion::zero(),
            scale: Vector3::zero(),
        }
    }

    pub fn only_rotation(rotation: Quaternion<f32>) -> Self {
        Self {
            position: Vector3::zero(),
            rotation,
            scale: Vector3::zero(),
        }
    }

    pub fn only_scale(scale: Vector3<f32>) -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::zero(),
            scale,
        }
    }

    pub fn zero() -> Self {
        Self {
            position: Vector3::zero(),
            rotation: Quaternion::zero(),
            scale: Vector3::zero(),
        }
    }

    pub fn apply_transform(&mut self, transform: Transform) {
        self.apply_position(transform.position);
        self.apply_rotation(transform.rotation);
        self.apply_scale(transform.scale);
    }

    pub fn position(&self) -> Vector3<f32> {
        self.position
    }

    pub fn set_position(&mut self, new_position: Vector3<f32>) {
        self.position = new_position;
    }

    pub fn apply_position(&mut self, other_position: Vector3<f32>) {
        self.position += other_position;
    }

    pub fn rotation(&self) -> Quaternion<f32> {
        self.rotation
    }

    pub fn set_rotation(&mut self, new_rotation: Quaternion<f32>) {
        self.rotation = new_rotation;
    }

    pub fn apply_rotation(&mut self, other_rotation: Quaternion<f32>) {
        self.rotation += other_rotation;
    }

    pub fn scale(&self) -> Vector3<f32> {
        self.scale
    }

    pub fn set_scale(&mut self, new_scale: Vector3<f32>) {
        self.scale = new_scale;
    }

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
