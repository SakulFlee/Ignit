//! ECS components for 2D physics.
//!
//! Gameplay describes **intent** with these components. Physics never reads its
//! own writeback back as intent: a dynamic body's [`Transform2D`] is an output,
//! and moving one takes an explicit [`TeleportRequest2D`].
//!
//! [`Transform2D`]: ignit_math::Transform2D

use cgmath::Vector2;
use ignit_2d::ColliderShape;
use ignit_ecs_bridge::Shape2D;
use ignit_physics::{BodyKind, CollisionLayers, PhysicsPose2D, PoseHistory};

/// A 2D rigid body.
///
/// Entities without this component are invisible to physics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody2D {
    /// How the body responds to simulation.
    pub kind: BodyKind,
    /// Multiplier for world gravity. `0.0` disables gravity for this body.
    pub gravity_scale: f32,
    /// Linear velocity damping per second.
    pub linear_damping: f32,
    /// Angular velocity damping per second.
    pub angular_damping: f32,
}

impl RigidBody2D {
    /// A body moved by gravity, forces, and contacts.
    pub fn dynamic() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
        }
    }

    /// A body moved by gameplay targets that still pushes dynamic bodies.
    pub fn kinematic() -> Self {
        Self {
            kind: BodyKind::Kinematic,
            ..Self::dynamic()
        }
    }

    /// Immovable level geometry.
    pub fn fixed() -> Self {
        Self {
            kind: BodyKind::Static,
            gravity_scale: 0.0,
            ..Self::dynamic()
        }
    }

    /// Sets the multiplier for world gravity.
    pub fn with_gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = scale;
        self
    }

    /// Sets the linear and angular velocity damping per second.
    pub fn with_damping(mut self, linear: f32, angular: f32) -> Self {
        self.linear_damping = linear;
        self.angular_damping = angular;
        self
    }
}

impl Default for RigidBody2D {
    fn default() -> Self {
        Self::dynamic()
    }
}

/// A 2D collider attached to the entity's rigid body.
///
/// `shape` and `offset` come straight from [`ignit_2d::ShapeCollider`], so the
/// rendered outline and the collider cannot drift apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Collider2D {
    /// Local-space shape of the collider.
    pub shape: ColliderShape,
    /// Local-space translation from the body origin to the collider centre.
    pub offset: Vector2<f32>,
    /// Collision membership and filters.
    pub layers: CollisionLayers,
    /// Sensors report overlaps but do not push.
    pub sensor: bool,
    /// Coulomb friction coefficient.
    pub friction: f32,
    /// Restitution coefficient, where `1.0` is perfectly elastic.
    pub restitution: f32,
    /// Opts into contact-force events above this threshold, in newtons.
    ///
    /// `None` disables them. Collision start/stop events are always reported.
    pub contact_force_threshold: Option<f32>,
}

impl Default for Collider2D {
    fn default() -> Self {
        Self {
            shape: ColliderShape::Ball { radius: 0.5 },
            offset: Vector2::new(0.0, 0.0),
            layers: CollisionLayers::ALL,
            sensor: false,
            friction: 0.5,
            restitution: 0.0,
            contact_force_threshold: None,
        }
    }
}

impl Collider2D {
    /// Creates a collider with `shape` and default material and layers.
    pub fn new(shape: ColliderShape) -> Self {
        Self {
            shape,
            ..Self::default()
        }
    }

    /// Builds a collider from a rendered shape, including its pivot offset.
    pub fn from_shape(shape: &Shape2D) -> Self {
        let collider = shape.to_collider_2d();
        Self {
            shape: collider.shape,
            offset: collider.offset,
            ..Self::default()
        }
    }

    /// Sets the collision membership and filter layers.
    pub fn with_layers(mut self, layers: CollisionLayers) -> Self {
        self.layers = layers;
        self
    }

    /// Makes the collider a sensor that reports overlaps without pushing.
    pub fn as_sensor(mut self) -> Self {
        self.sensor = true;
        self
    }

    /// Sets the Coulomb friction coefficient.
    pub fn with_friction(mut self, friction: f32) -> Self {
        self.friction = friction;
        self
    }

    /// Sets the restitution coefficient.
    pub fn with_restitution(mut self, restitution: f32) -> Self {
        self.restitution = restitution;
        self
    }

    /// Reports [`ContactEvent2D`](crate::ContactEvent2D) when the contact force
    /// exceeds `threshold` newtons.
    ///
    /// Start/stop collision events are always reported and do not need this.
    pub fn with_contact_force_events(mut self, threshold: f32) -> Self {
        self.contact_force_threshold = Some(threshold.max(0.0));
        self
    }
}

/// Linear and angular velocity, in metres per second and radians per second.
///
/// Writable every frame for dynamic bodies. Use [`TeleportRequest2D`] to move a
/// body without preserving velocity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Velocity2D {
    /// Linear velocity in metres per second.
    pub linear: Vector2<f32>,
    /// Angular velocity in radians per second.
    pub angular: f32,
}

impl Default for Velocity2D {
    fn default() -> Self {
        Self {
            linear: Vector2::new(0.0, 0.0),
            angular: 0.0,
        }
    }
}

impl Velocity2D {
    /// Creates a velocity from linear and angular components.
    pub fn new(linear: Vector2<f32>, angular: f32) -> Self {
        Self { linear, angular }
    }
}

/// Moves a body to an exact pose on the next physics prepare pass.
///
/// The request is **consumed**: the prepare pass removes the component after
/// applying it, so a teleport can never be re-applied on a later frame. This is
/// the only supported way to move a dynamic body from gameplay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TeleportRequest2D {
    /// The target pose to apply on the next prepare pass.
    pub pose: PhysicsPose2D,
}

impl TeleportRequest2D {
    /// Creates a teleport request for `pose`.
    pub fn new(pose: PhysicsPose2D) -> Self {
        Self { pose }
    }

    /// Creates a teleport request with no rotation at `position`.
    pub fn from_position(position: Vector2<f32>) -> Self {
        Self::new(PhysicsPose2D::from_position(cgmath::Point2::new(
            position.x, position.y,
        )))
    }
}

/// Drives a kinematic body towards `pose` on the next prepare pass.
///
/// Kinematic bodies follow this target exactly; the solver then pushes dynamic
/// bodies out of the way. The component stays in place while the target is
/// meant to persist, so an unmoving target keeps the body still.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KinematicTarget2D {
    /// The pose the kinematic body should reach.
    pub pose: PhysicsPose2D,
}

impl KinematicTarget2D {
    /// Creates a kinematic target for `pose`.
    pub fn new(pose: PhysicsPose2D) -> Self {
        Self { pose }
    }
}

/// Automatic step-over tuning for [`CharacterController2D`].
///
/// All distances are absolute metres. Rapier's own defaults are relative to the
/// character's size; the engine uses metres so a setting reads the same for
/// every character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoStep2D {
    /// Tallest obstacle the character can step onto.
    pub max_height: f32,
    /// Free width that must remain beyond a step for it to be taken.
    pub min_width: f32,
    /// Whether the character can also step onto dynamic bodies.
    pub include_dynamic_bodies: bool,
}

impl Default for AutoStep2D {
    fn default() -> Self {
        Self {
            max_height: 0.25,
            min_width: 0.5,
            include_dynamic_bodies: true,
        }
    }
}

/// Moves a kinematic body as a platformer or top-down character.
///
/// The entity needs a [`RigidBody2D::kinematic`] body and a [`Collider2D`]; the
/// controller is ignored for any other body kind. It resolves slopes, steps,
/// and gravity against solid geometry before the normal simulation step, so it
/// pushes dynamic bodies without being pushed around by them.
///
/// [`CharacterController2D::desired_velocity`] is the movement intent. Gravity
/// and jumps add a separate vertical velocity on top of its `y` component, so
/// a gravity-driven game leaves `y` at zero. [`Velocity2D`] is not applied to
/// characters.
///
/// Jump with [`JumpRequest2D`]; the result of the last step is published as
/// [`CharacterState2D`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterController2D {
    /// Velocity intent for this frame, in metres per second.
    pub desired_velocity: Vector2<f32>,
    /// Gap kept between the character and obstacles, in metres.
    pub offset: f32,
    /// Whether the character slides along obstacles instead of stopping.
    pub slide: bool,
    /// Automatic step-over. `None` disables stepping.
    pub autostep: Option<AutoStep2D>,
    /// Ground snap distance in metres. `None` disables snapping.
    pub snap_to_ground: Option<f32>,
    /// Steepest climbable slope in degrees.
    pub max_slope_climb_angle: f32,
    /// Slope angle in degrees above which the character slides back down.
    pub min_slope_slide_angle: f32,
    /// Multiplier for world gravity. `0.0` floats and enables top-down games.
    pub gravity_scale: f32,
    /// Take-off speed of a jump, in metres per second.
    pub jump_speed: f32,
}

impl Default for CharacterController2D {
    fn default() -> Self {
        Self {
            desired_velocity: Vector2::new(0.0, 0.0),
            offset: 0.01,
            slide: true,
            autostep: Some(AutoStep2D::default()),
            snap_to_ground: Some(0.2),
            max_slope_climb_angle: 45.0,
            min_slope_slide_angle: 30.0,
            gravity_scale: 1.0,
            jump_speed: 5.0,
        }
    }
}

impl CharacterController2D {
    /// Creates a controller with the default platformer settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the desired movement velocity.
    pub fn with_desired_velocity(mut self, velocity: Vector2<f32>) -> Self {
        self.desired_velocity = velocity;
        self
    }

    /// Sets the gap kept between the character and obstacles, clamping negatives to zero.
    pub fn with_offset(mut self, offset: f32) -> Self {
        self.offset = offset.max(0.0);
        self
    }

    /// Enables automatic step-over with the given tuning.
    pub fn with_autostep(mut self, autostep: AutoStep2D) -> Self {
        self.autostep = Some(autostep);
        self
    }

    /// Disables automatic step-over.
    pub fn without_autostep(mut self) -> Self {
        self.autostep = None;
        self
    }

    /// Enables ground snapping within `distance` metres, clamping negatives to zero.
    pub fn with_snap_to_ground(mut self, distance: f32) -> Self {
        self.snap_to_ground = Some(distance.max(0.0));
        self
    }

    /// Disables ground snapping.
    pub fn without_snap_to_ground(mut self) -> Self {
        self.snap_to_ground = None;
        self
    }

    /// Sets the climbable and slide-down slope limits, in degrees.
    pub fn with_slopes(mut self, climb_angle: f32, slide_angle: f32) -> Self {
        self.max_slope_climb_angle = climb_angle;
        self.min_slope_slide_angle = slide_angle;
        self
    }

    /// Sets the multiplier for world gravity.
    pub fn with_gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = scale;
        self
    }

    /// Sets the take-off speed of a jump, clamping negatives to zero.
    pub fn with_jump_speed(mut self, speed: f32) -> Self {
        self.jump_speed = speed.max(0.0);
        self
    }
}

/// Asks a [`CharacterController2D`] to jump on the next simulation step.
///
/// The request is consumed by that step even if the character is airborne, so
/// a late jump cannot fire when the character lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JumpRequest2D;

/// The result of a [`CharacterController2D`]'s last completed step.
///
/// Written by physics only.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CharacterState2D {
    /// The character is standing on a floor.
    pub grounded: bool,
    /// Vertical velocity in metres per second, positive up.
    pub vertical_velocity: f32,
    /// The character slides down a slope steeper than its slide angle.
    pub is_sliding_down_slope: bool,
}

impl CharacterState2D {
    /// Creates a character state from its published fields.
    pub fn new(grounded: bool, vertical_velocity: f32, is_sliding_down_slope: bool) -> Self {
        Self {
            grounded,
            vertical_velocity,
            is_sliding_down_slope,
        }
    }
}

/// The confirmed physics pose history of a body.
///
/// Written by physics only. Rendering should read
/// [`PhysicsPose2DComponent::interpolated`] with the fixed-step alpha rather
/// than the raw transform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsPose2DComponent(pub PoseHistory<PhysicsPose2D>);

impl PhysicsPose2DComponent {
    /// Creates a pose history seeded with `pose`.
    pub fn new(pose: PhysicsPose2D) -> Self {
        Self(PoseHistory::new(pose))
    }

    /// Returns the pose interpolated between the last two steps at `alpha`.
    pub fn interpolated(&self, alpha: f32) -> PhysicsPose2D {
        self.0.interpolated(alpha)
    }

    /// Returns the most recent confirmed pose.
    pub fn current(&self) -> PhysicsPose2D {
        self.0.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::Point2;
    use ignit_2d::ShapeGeometry;

    #[test]
    fn rigid_body_presets_use_the_expected_kinds() {
        assert_eq!(RigidBody2D::dynamic().kind, BodyKind::Dynamic);
        assert_eq!(RigidBody2D::kinematic().kind, BodyKind::Kinematic);
        assert_eq!(RigidBody2D::fixed().kind, BodyKind::Static);
        assert_eq!(RigidBody2D::fixed().gravity_scale, 0.0);
    }

    #[test]
    fn collider_from_shape_keeps_the_pivot_offset() {
        let shape =
            Shape2D::quad(Vector2::new(2.0, 2.0), [1.0; 4]).with_pivot(Vector2::new(0.0, 0.0));
        let collider = Collider2D::from_shape(&shape);

        assert_eq!(collider.offset, Vector2::new(1.0, 1.0));
        assert!(matches!(collider.shape, ColliderShape::Cuboid { .. }));
    }

    #[test]
    fn collider_shape_matches_the_rendered_geometry() {
        let shape = Shape2D::circle(0.75, [1.0; 4]);
        let collider = Collider2D::from_shape(&shape);

        let expected = ShapeGeometry::circle(0.75).collider();
        assert_eq!(collider.shape, expected.shape);
    }

    #[test]
    fn teleport_requests_are_explicit() {
        let request = TeleportRequest2D::from_position(Vector2::new(3.0, -2.0));
        assert_eq!(request.pose.position, Point2::new(3.0, -2.0));
        assert_eq!(request.pose.rotation, 0.0);
    }

    #[test]
    fn character_controller_defaults_are_platformer_friendly() {
        let controller = CharacterController2D::new();

        assert_eq!(controller.desired_velocity, Vector2::new(0.0, 0.0));
        assert!(controller.offset > 0.0);
        assert!(controller.slide);
        assert!(controller.autostep.is_some());
        assert!(controller.gravity_scale > 0.0);
        assert!(controller.jump_speed > 0.0);
    }

    #[test]
    fn character_controller_builders_configure_traversal() {
        let controller = CharacterController2D::new()
            .without_autostep()
            .without_snap_to_ground()
            .with_slopes(50.0, 35.0)
            .with_gravity_scale(0.0)
            .with_jump_speed(-2.0)
            .with_offset(-1.0);

        assert!(controller.autostep.is_none());
        assert!(controller.snap_to_ground.is_none());
        assert_eq!(controller.max_slope_climb_angle, 50.0);
        assert_eq!(controller.min_slope_slide_angle, 35.0);
        assert_eq!(controller.gravity_scale, 0.0);
        assert_eq!(controller.jump_speed, 0.0);
        assert_eq!(controller.offset, 0.0);
    }

    #[test]
    fn pose_component_interpolates_between_steps() {
        let mut history =
            PhysicsPose2DComponent::new(PhysicsPose2D::from_position(Point2::new(0.0, 0.0)));
        history
            .0
            .push(PhysicsPose2D::from_position(Point2::new(4.0, 0.0)));

        assert_eq!(history.interpolated(0.5).position, Point2::new(2.0, 0.0));
        assert_eq!(history.current().position, Point2::new(4.0, 0.0));
    }
}
