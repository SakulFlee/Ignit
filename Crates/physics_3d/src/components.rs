//! ECS components for 3D physics.
//!
//! Gameplay describes **intent** with these components. Physics never reads its
//! own writeback back as intent: a dynamic body's `Position`/`Rotation` are
//! outputs, and moving one takes an explicit [`TeleportRequest3D`].

use cgmath::{Point3, Vector3};
use ignit_physics::{BodyKind, CollisionLayers, PhysicsPose3D, PoseHistory};

/// A 3D collider shape in metres.
///
/// Kept free of Rapier so gameplay code can describe colliders without knowing
/// the backend. Convert glTF meshes into [`ConvexPolygon`](Self::ConvexPolygon)
/// hulls at import time.
#[derive(Debug, Clone, PartialEq)]
pub enum ColliderShape3D {
    /// Axis-aligned box.
    Cuboid { half_extents: Vector3<f32> },
    /// Sphere.
    Ball { radius: f32 },
    /// Capsule aligned with +Y.
    Capsule { half_height: f32, radius: f32 },
    /// Convex hull of world-local points.
    ConvexPolygon { points: Vec<Point3<f32>> },
}

impl ColliderShape3D {
    pub fn cuboid(half_extents: Vector3<f32>) -> Self {
        Self::Cuboid { half_extents }
    }

    pub fn ball(radius: f32) -> Self {
        Self::Ball { radius }
    }

    pub fn capsule(half_height: f32, radius: f32) -> Self {
        Self::Capsule {
            half_height,
            radius,
        }
    }

    pub fn convex_hull(points: Vec<Point3<f32>>) -> Self {
        Self::ConvexPolygon { points }
    }
}

/// A 3D rigid body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody3D {
    pub kind: BodyKind,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
}

impl RigidBody3D {
    pub fn dynamic() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
        }
    }

    pub fn kinematic() -> Self {
        Self {
            kind: BodyKind::Kinematic,
            ..Self::dynamic()
        }
    }

    pub fn fixed() -> Self {
        Self {
            kind: BodyKind::Static,
            gravity_scale: 0.0,
            ..Self::dynamic()
        }
    }

    pub fn with_gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = scale;
        self
    }

    pub fn with_damping(mut self, linear: f32, angular: f32) -> Self {
        self.linear_damping = linear;
        self.angular_damping = angular;
        self
    }
}

impl Default for RigidBody3D {
    fn default() -> Self {
        Self::dynamic()
    }
}

/// How two friction or restitution values are combined.
///
/// Mirrors the rules used by glTF physics and Rapier so an imported material
/// can be mapped without losing information.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CombineRule3D {
    #[default]
    Average,
    Min,
    Multiply,
    Max,
}

/// Physical surface properties for a 3D collider.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsMaterial3D {
    pub friction: f32,
    pub restitution: f32,
    /// Mass density in kilograms per cubic metre.
    pub density: f32,
    pub friction_combine: CombineRule3D,
    pub restitution_combine: CombineRule3D,
}

impl Default for PhysicsMaterial3D {
    fn default() -> Self {
        Self {
            friction: 0.5,
            restitution: 0.0,
            density: 1.0,
            friction_combine: CombineRule3D::Average,
            restitution_combine: CombineRule3D::Average,
        }
    }
}

impl PhysicsMaterial3D {
    pub fn new(friction: f32, restitution: f32) -> Self {
        Self {
            friction,
            restitution,
            ..Self::default()
        }
    }

    pub fn with_density(mut self, density: f32) -> Self {
        self.density = density.max(0.0);
        self
    }

    pub fn with_combine_rules(
        mut self,
        friction: CombineRule3D,
        restitution: CombineRule3D,
    ) -> Self {
        self.friction_combine = friction;
        self.restitution_combine = restitution;
        self
    }
}

/// A 3D collider attached to the entity's rigid body.
#[derive(Debug, Clone, PartialEq)]
pub struct Collider3D {
    pub shape: ColliderShape3D,
    /// Local-space translation from the body origin to the collider centre.
    pub offset: Vector3<f32>,
    pub layers: CollisionLayers,
    pub sensor: bool,
    pub friction: f32,
    pub restitution: f32,
    /// Mass density in kilograms per cubic metre.
    pub density: f32,
    pub friction_combine: CombineRule3D,
    pub restitution_combine: CombineRule3D,
    /// Opts into contact-force events above this threshold, in newtons.
    pub contact_force_threshold: Option<f32>,
}

impl Default for Collider3D {
    fn default() -> Self {
        Self {
            shape: ColliderShape3D::Ball { radius: 0.5 },
            offset: Vector3::new(0.0, 0.0, 0.0),
            layers: CollisionLayers::ALL,
            sensor: false,
            friction: 0.5,
            restitution: 0.0,
            density: 1.0,
            friction_combine: CombineRule3D::Average,
            restitution_combine: CombineRule3D::Average,
            contact_force_threshold: None,
        }
    }
}

impl Collider3D {
    pub fn new(shape: ColliderShape3D) -> Self {
        Self {
            shape,
            ..Self::default()
        }
    }

    pub fn with_layers(mut self, layers: CollisionLayers) -> Self {
        self.layers = layers;
        self
    }

    pub fn as_sensor(mut self) -> Self {
        self.sensor = true;
        self
    }

    pub fn with_friction(mut self, friction: f32) -> Self {
        self.friction = friction;
        self
    }

    pub fn with_restitution(mut self, restitution: f32) -> Self {
        self.restitution = restitution;
        self
    }

    /// Reports [`ContactEvent3D`](crate::ContactEvent3D) when the contact force
    /// exceeds `threshold` newtons.
    ///
    /// Start/stop collision events are always reported and do not need this.
    pub fn with_contact_force_events(mut self, threshold: f32) -> Self {
        self.contact_force_threshold = Some(threshold.max(0.0));
        self
    }

    pub fn with_density(mut self, density: f32) -> Self {
        self.density = density.max(0.0);
        self
    }

    pub fn with_combine_rules(
        mut self,
        friction: CombineRule3D,
        restitution: CombineRule3D,
    ) -> Self {
        self.friction_combine = friction;
        self.restitution_combine = restitution;
        self
    }

    /// Applies a glTF/VRM material description in one call.
    pub fn with_material(mut self, material: PhysicsMaterial3D) -> Self {
        self.friction = material.friction;
        self.restitution = material.restitution;
        self.density = material.density;
        self.friction_combine = material.friction_combine;
        self.restitution_combine = material.restitution_combine;
        self
    }
}

/// Linear and angular velocity in metres per second and radians per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Velocity3D {
    pub linear: Vector3<f32>,
    pub angular: Vector3<f32>,
}

impl Velocity3D {
    pub fn new(linear: Vector3<f32>, angular: Vector3<f32>) -> Self {
        Self { linear, angular }
    }
}

impl Default for Velocity3D {
    fn default() -> Self {
        Self {
            linear: Vector3::new(0.0, 0.0, 0.0),
            angular: Vector3::new(0.0, 0.0, 0.0),
        }
    }
}

/// Moves a body to an exact pose on the next physics prepare pass.
///
/// Consumed on use, so a teleport cannot be re-applied later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TeleportRequest3D {
    pub pose: PhysicsPose3D,
}

impl TeleportRequest3D {
    pub fn new(pose: PhysicsPose3D) -> Self {
        Self { pose }
    }

    pub fn from_position(position: Vector3<f32>) -> Self {
        Self::new(PhysicsPose3D::from_position(Point3::new(
            position.x, position.y, position.z,
        )))
    }
}

/// Drives a kinematic body towards `pose`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KinematicTarget3D {
    pub pose: PhysicsPose3D,
}

impl KinematicTarget3D {
    pub fn new(pose: PhysicsPose3D) -> Self {
        Self { pose }
    }
}

/// Automatic step-over tuning for [`CharacterController3D`].
///
/// All distances are absolute metres. Rapier's own defaults are relative to the
/// character's size; the engine uses metres so a setting reads the same for
/// every character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoStep3D {
    /// Tallest obstacle the character can step onto.
    pub max_height: f32,
    /// Free width that must remain beyond a step for it to be taken.
    pub min_width: f32,
    /// Whether the character can also step onto dynamic bodies.
    pub include_dynamic_bodies: bool,
}

impl Default for AutoStep3D {
    fn default() -> Self {
        Self {
            max_height: 0.35,
            min_width: 0.5,
            include_dynamic_bodies: true,
        }
    }
}

/// Moves a kinematic body as a first- or third-person character.
///
/// The entity needs a [`RigidBody3D::kinematic`] body and a [`Collider3D`]; the
/// controller is ignored for any other body kind. It resolves slopes, steps,
/// and gravity against solid geometry before the normal simulation step, so it
/// pushes dynamic bodies without being pushed around by them.
///
/// [`CharacterController3D::desired_velocity`] is the horizontal movement
/// intent. Gravity and jumps add a separate vertical velocity on top of its `y`
/// component. [`Velocity3D`] is not applied to characters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterController3D {
    /// Horizontal velocity intent for this frame, in metres per second.
    pub desired_velocity: Vector3<f32>,
    /// Gap kept between the character and obstacles, in metres.
    pub offset: f32,
    /// Whether the character slides along obstacles instead of stopping.
    pub slide: bool,
    /// Automatic step-over. `None` disables stepping.
    pub autostep: Option<AutoStep3D>,
    /// Ground snap distance in metres. `None` disables snapping.
    pub snap_to_ground: Option<f32>,
    /// Steepest climbable slope in degrees.
    pub max_slope_climb_angle: f32,
    /// Slope angle in degrees above which the character slides back down.
    pub min_slope_slide_angle: f32,
    /// Multiplier for world gravity. `0.0` floats.
    pub gravity_scale: f32,
    /// Take-off speed of a jump, in metres per second.
    pub jump_speed: f32,
}

impl Default for CharacterController3D {
    fn default() -> Self {
        Self {
            desired_velocity: Vector3::new(0.0, 0.0, 0.0),
            offset: 0.01,
            slide: true,
            autostep: Some(AutoStep3D::default()),
            snap_to_ground: Some(0.3),
            max_slope_climb_angle: 45.0,
            min_slope_slide_angle: 40.0,
            gravity_scale: 1.0,
            jump_speed: 5.0,
        }
    }
}

impl CharacterController3D {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_desired_velocity(mut self, velocity: Vector3<f32>) -> Self {
        self.desired_velocity = velocity;
        self
    }

    pub fn without_autostep(mut self) -> Self {
        self.autostep = None;
        self
    }

    pub fn with_autostep(mut self, autostep: AutoStep3D) -> Self {
        self.autostep = Some(autostep);
        self
    }

    pub fn with_slopes(mut self, climb_angle: f32, slide_angle: f32) -> Self {
        self.max_slope_climb_angle = climb_angle;
        self.min_slope_slide_angle = slide_angle;
        self
    }

    pub fn with_gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = scale;
        self
    }

    pub fn with_jump_speed(mut self, speed: f32) -> Self {
        self.jump_speed = speed.max(0.0);
        self
    }
}

/// Asks a [`CharacterController3D`] to jump on the next simulation step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JumpRequest3D;

/// The result of a [`CharacterController3D`]'s last completed step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CharacterState3D {
    /// The character is standing on a floor.
    pub grounded: bool,
    /// Vertical velocity in metres per second, positive up.
    pub vertical_velocity: f32,
    /// The character slides down a slope steeper than its slide angle.
    pub is_sliding_down_slope: bool,
}

impl CharacterState3D {
    pub fn new(grounded: bool, vertical_velocity: f32, is_sliding_down_slope: bool) -> Self {
        Self {
            grounded,
            vertical_velocity,
            is_sliding_down_slope,
        }
    }
}

/// The confirmed physics pose history of a 3D body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsPose3DComponent(pub PoseHistory<PhysicsPose3D>);

impl PhysicsPose3DComponent {
    pub fn new(pose: PhysicsPose3D) -> Self {
        Self(PoseHistory::new(pose))
    }

    pub fn interpolated(&self, alpha: f32) -> PhysicsPose3D {
        self.0.interpolated(alpha)
    }

    pub fn current(&self) -> PhysicsPose3D {
        self.0.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_use_the_expected_kinds() {
        assert_eq!(RigidBody3D::dynamic().kind, BodyKind::Dynamic);
        assert_eq!(RigidBody3D::kinematic().kind, BodyKind::Kinematic);
        assert_eq!(RigidBody3D::fixed().kind, BodyKind::Static);
        assert_eq!(RigidBody3D::fixed().gravity_scale, 0.0);
    }

    #[test]
    fn collider_builders_keep_their_shape() {
        assert!(matches!(
            Collider3D::new(ColliderShape3D::cuboid(Vector3::new(1.0, 2.0, 3.0)))
                .with_friction(0.9)
                .shape,
            ColliderShape3D::Cuboid { .. }
        ));
        assert!(
            Collider3D::new(ColliderShape3D::ball(0.5))
                .as_sensor()
                .sensor
        );
        assert!(matches!(
            ColliderShape3D::capsule(1.0, 0.25),
            ColliderShape3D::Capsule { .. }
        ));
        assert!(matches!(
            ColliderShape3D::convex_hull(vec![Point3::new(0.0, 0.0, 0.0)]),
            ColliderShape3D::ConvexPolygon { .. }
        ));
    }

    #[test]
    fn gltf_materials_map_onto_collider_fields() {
        let material = PhysicsMaterial3D::new(0.7, 0.3)
            .with_density(1200.0)
            .with_combine_rules(CombineRule3D::Max, CombineRule3D::Min);
        let collider = Collider3D::new(ColliderShape3D::ball(0.25)).with_material(material);

        assert_eq!(collider.friction, 0.7);
        assert_eq!(collider.restitution, 0.3);
        assert_eq!(collider.density, 1200.0);
        assert_eq!(collider.friction_combine, CombineRule3D::Max);
        assert_eq!(collider.restitution_combine, CombineRule3D::Min);
    }

    #[test]
    fn teleport_requests_carry_the_full_pose() {
        let request = TeleportRequest3D::from_position(Vector3::new(1.0, 2.0, 3.0));
        assert_eq!(request.pose.position, Point3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn pose_history_interpolates() {
        let start = PhysicsPose3D::from_position(Point3::new(0.0, 0.0, 0.0));
        let end = PhysicsPose3D::from_position(Point3::new(0.0, 10.0, 0.0));

        let mut component = PhysicsPose3DComponent::new(start);
        component.0.push(end);

        assert_eq!(
            component.interpolated(0.5).position,
            Point3::new(0.0, 5.0, 0.0)
        );
    }
}
