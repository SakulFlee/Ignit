use cgmath::{Matrix4, Rad, Vector2, Vector3};

/// A 2D transform: translation, rotation in radians, and scale.
///
/// The transform is applied in scale, rotation, translation order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform2D {
    /// Translation in 2D space.
    pub position: Vector2<f32>,
    /// Counter-clockwise rotation in radians.
    pub rotation: f32,
    /// Per-axis 2D scale.
    pub scale: Vector2<f32>,
}

impl Transform2D {
    /// Creates a 2D transform from translation, rotation in radians, and scale.
    pub fn new(position: Vector2<f32>, rotation: f32, scale: Vector2<f32>) -> Self {
        Self {
            position,
            rotation,
            scale,
        }
    }

    /// The identity transform: origin, no rotation, unit scale.
    pub fn identity() -> Self {
        Self {
            position: Vector2::new(0.0, 0.0),
            rotation: 0.0,
            scale: Vector2::new(1.0, 1.0),
        }
    }

    /// Creates a transform with only a translation.
    pub fn from_translation(position: Vector2<f32>) -> Self {
        Self {
            position,
            ..Self::identity()
        }
    }

    /// Transform a point from local space into world space.
    pub fn transform_point(&self, point: Vector2<f32>) -> Vector2<f32> {
        let scaled = Vector2::new(point.x * self.scale.x, point.y * self.scale.y);
        let (sin, cos) = self.rotation.sin_cos();

        Vector2::new(
            scaled.x * cos - scaled.y * sin + self.position.x,
            scaled.x * sin + scaled.y * cos + self.position.y,
        )
    }

    /// Build the equivalent 4x4 matrix. Useful for sharing with shader code.
    pub fn to_matrix(&self) -> Matrix4<f32> {
        Matrix4::from_translation(Vector3::new(self.position.x, self.position.y, 0.0))
            * Matrix4::from_angle_z(Rad(self.rotation))
            * Matrix4::from_nonuniform_scale(self.scale.x, self.scale.y, 1.0)
    }
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::identity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::InnerSpace;

    fn assert_vec2_eq(actual: Vector2<f32>, expected: Vector2<f32>) {
        assert!(
            (actual - expected).magnitude() < 1e-5,
            "expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn identity_is_a_no_op() {
        let transform = Transform2D::identity();
        assert_vec2_eq(
            transform.transform_point(Vector2::new(3.0, -4.0)),
            Vector2::new(3.0, -4.0),
        );
    }

    #[test]
    fn translation_is_applied_after_scale_and_rotation() {
        let transform = Transform2D {
            position: Vector2::new(10.0, 20.0),
            rotation: std::f32::consts::FRAC_PI_2,
            scale: Vector2::new(2.0, 3.0),
        };

        assert_vec2_eq(
            transform.transform_point(Vector2::new(1.0, 0.0)),
            Vector2::new(10.0, 22.0),
        );
    }

    #[test]
    fn matrix_matches_transform_point() {
        let transform = Transform2D {
            position: Vector2::new(-2.0, 4.0),
            rotation: 0.37,
            scale: Vector2::new(1.5, 0.5),
        };
        let point = Vector2::new(0.75, -1.25);
        let matrix_point = transform.to_matrix() * point.extend(0.0).extend(1.0);

        assert_vec2_eq(
            transform.transform_point(point),
            Vector2::new(matrix_point.x, matrix_point.y),
        );
    }
}
