//! Conversions between serializable 2D scene physics and runtime components.
//!
//! The scene document types live in `ignit_2d::document` and contain no Rapier
//! types. These helpers map them onto [`RigidBody2D`], [`Collider2D`], and
//! [`PhysicsModule2D`] inside the backend crate, where Rapier is allowed.

use cgmath::Vector2;
use ignit_2d::ShapeCollider;
use ignit_2d::document::{
    Scene2DCollider, Scene2DMotion, Scene2DPhysics, Scene2DPhysicsSettings, Scene2DShape,
};
use ignit_physics::BodyKind;

use crate::components::{Collider2D, RigidBody2D};
use crate::module::PhysicsModule2D;

impl PhysicsModule2D {
    /// Creates module settings from a serializable 2D scene physics block.
    pub fn from_scene_2d(settings: &Scene2DPhysicsSettings) -> Self {
        Self::new()
            .with_gravity(Vector2::new(settings.gravity[0], settings.gravity[1]))
            .with_rate_hz(settings.rate_hz)
            .with_pixels_per_meter(settings.pixels_per_meter)
    }

    /// Projects these module settings into a serializable 2D scene physics
    /// block.
    pub fn to_scene_2d(&self) -> Scene2DPhysicsSettings {
        Scene2DPhysicsSettings {
            gravity: [self.gravity.x, self.gravity.y],
            rate_hz: self.rate_hz,
            pixels_per_meter: self.pixels_per_meter,
        }
    }
}

impl RigidBody2D {
    /// Builds a rigid body from a serializable 2D scene physics declaration.
    pub fn from_scene_2d(physics: &Scene2DPhysics) -> Self {
        let mut body = match physics.motion {
            Scene2DMotion::Static => Self::fixed(),
            Scene2DMotion::Dynamic => Self::dynamic(),
            Scene2DMotion::Kinematic => Self::kinematic(),
        };
        body.gravity_scale = physics.gravity_scale;
        body.linear_damping = physics.linear_damping;
        body.angular_damping = physics.angular_damping;
        body
    }
}

impl Collider2D {
    /// Builds a collider from a scene physics declaration, resolving
    /// [`Scene2DCollider::Auto`] against the owning shape.
    pub fn from_scene_2d(physics: &Scene2DPhysics, shape: &Scene2DShape) -> Self {
        let resolved = physics.collider(shape);
        let mut collider = Self::new(resolved.shape);
        collider.offset = resolved.offset;
        collider.sensor = physics.sensor;
        collider.friction = physics.friction;
        collider.restitution = physics.restitution;
        collider.contact_force_threshold = physics.contact_force_threshold;
        collider
    }

    /// Projects this collider's shape into a document collider.
    ///
    /// The result is always explicit (for example [`Scene2DCollider::Cuboid`])
    /// because the runtime collider has already forgotten whether it came from
    /// an automatic shape derivation.
    pub fn to_scene_2d_collider(&self) -> Scene2DCollider {
        Scene2DCollider::from_collider_shape(&self.shape)
    }
}

/// Returns the body motion kind matching a runtime [`BodyKind`].
pub fn scene_2d_motion_from_body_kind(kind: BodyKind) -> Scene2DMotion {
    match kind {
        BodyKind::Static => Scene2DMotion::Static,
        BodyKind::Dynamic => Scene2DMotion::Dynamic,
        BodyKind::Kinematic => Scene2DMotion::Kinematic,
    }
}

/// Combines runtime body and collider components into a scene physics
/// declaration.
pub fn scene_2d_physics_from_components(
    body: &RigidBody2D,
    collider: &Collider2D,
) -> Scene2DPhysics {
    Scene2DPhysics {
        motion: scene_2d_motion_from_body_kind(body.kind),
        gravity_scale: body.gravity_scale,
        linear_damping: body.linear_damping,
        angular_damping: body.angular_damping,
        collider: collider.to_scene_2d_collider(),
        sensor: collider.sensor,
        friction: collider.friction,
        restitution: collider.restitution,
        contact_force_threshold: collider.contact_force_threshold,
    }
}

/// Returns the runtime shape collider for a scene shape without building a
/// full [`Collider2D`].
pub fn scene_2d_shape_collider(shape: &Scene2DShape) -> ShapeCollider {
    shape.collider()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Vector2;
    use ignit_2d::ColliderShape;
    use ignit_2d::document::{
        Scene2DPhysics, Scene2DPhysicsSettings, Scene2DShape, Scene2DShapeKind,
    };

    #[test]
    fn physics_module_settings_round_trip_through_scene_settings() {
        let settings = Scene2DPhysicsSettings {
            gravity: [1.5, -3.25],
            rate_hz: 120.0,
            pixels_per_meter: 48.0,
        };
        let module = PhysicsModule2D::from_scene_2d(&settings);
        assert_eq!(module.to_scene_2d(), settings);
    }

    #[test]
    fn rigid_body_and_auto_collider_convert_from_scene_physics() {
        let shape = Scene2DShape {
            shape: Scene2DShapeKind::Rect,
            size: [2.0, 2.0],
            pivot: [0.0, 0.0],
            ..Scene2DShape::default()
        };
        let physics = Scene2DPhysics {
            motion: Scene2DMotion::Dynamic,
            gravity_scale: 0.5,
            linear_damping: 0.2,
            angular_damping: 0.3,
            sensor: true,
            friction: 0.9,
            restitution: 0.4,
            contact_force_threshold: Some(12.0),
            ..Scene2DPhysics::default()
        };

        let body = RigidBody2D::from_scene_2d(&physics);
        assert_eq!(body.kind, BodyKind::Dynamic);
        assert_eq!(body.gravity_scale, 0.5);
        assert_eq!(body.linear_damping, 0.2);
        assert_eq!(body.angular_damping, 0.3);

        let collider = Collider2D::from_scene_2d(&physics, &shape);
        let expected = shape.collider();
        assert_eq!(collider.shape, expected.shape);
        assert_eq!(collider.offset, expected.offset);
        assert_eq!(collider.offset, Vector2::new(1.0, 1.0));
        assert!(matches!(collider.shape, ColliderShape::Cuboid { .. }));
        assert!(collider.sensor);
        assert_eq!(collider.friction, 0.9);
        assert_eq!(collider.restitution, 0.4);
        assert_eq!(collider.contact_force_threshold, Some(12.0));

        let projected = scene_2d_physics_from_components(&body, &collider);
        assert_eq!(projected.motion, Scene2DMotion::Dynamic);
        assert_eq!(projected.gravity_scale, 0.5);
        assert!(projected.sensor);
        assert_eq!(projected.friction, 0.9);
        assert_eq!(projected.restitution, 0.4);
        assert_eq!(
            projected.collider,
            Scene2DCollider::Cuboid {
                half_extents: [1.0, 1.0]
            }
        );
    }

    #[test]
    fn explicit_collider_and_motion_variants_convert() {
        let shape = Scene2DShape::new(Scene2DShapeKind::Circle, [1.0, 1.0], [1.0; 4]);
        let physics = Scene2DPhysics {
            motion: Scene2DMotion::Kinematic,
            collider: Scene2DCollider::Ball { radius: 0.75 },
            ..Scene2DPhysics::default()
        };
        let body = RigidBody2D::from_scene_2d(&physics);
        assert_eq!(body.kind, BodyKind::Kinematic);
        let collider = Collider2D::from_scene_2d(&physics, &shape);
        assert_eq!(collider.shape, ColliderShape::Ball { radius: 0.75 });
        assert_eq!(collider.offset, Vector2::new(0.0, 0.0));
        assert_eq!(
            scene_2d_motion_from_body_kind(BodyKind::Static),
            Scene2DMotion::Static
        );
        assert_eq!(scene_2d_shape_collider(&shape), shape.collider());
    }
}
