//! Pose ownership, history, and interpolation.
//!
//! ## Why ownership is explicit
//!
//! If physics wrote its result straight into the gameplay transform, the next
//! frame could not tell that transform from fresh gameplay input. The body
//! would then be teleported back to where physics already put it, or worse, the
//! game would fight the solver.
//!
//! The rule is:
//!
//! - **Gameplay** writes intent: a transform, a teleport request, a kinematic
//!   target, forces, or a velocity.
//! - **Physics** owns [`PhysicsPose2D`] / [`PhysicsPose3D`]: the confirmed
//!   previous and current poses.
//! - **Rendering** reads an *interpolated* pose from
//!   [`PoseHistory::interpolated`], never the raw gameplay transform, for
//!   bodies simulated by physics.
//!
//! Teleport requests are consumed (removed) by the physics prepare pass. There
//! is therefore no path by which a physics writeback is re-read as intent.

use cgmath::{InnerSpace, Point2, Point3, Quaternion};

/// How a body responds to simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
    /// Moved by forces, gravity, and contacts; physics owns the pose.
    #[default]
    Dynamic,
    /// Moved by gameplay towards an explicit target; physics resolves
    /// collisions but never applies forces to it.
    Kinematic,
    /// Never moves. Cheapest option for level geometry.
    Static,
}

impl BodyKind {
    /// Whether physics is the authority for this body's pose.
    ///
    /// Dynamic bodies are written back by physics. Kinematic bodies follow
    /// gameplay-provided targets. Static bodies never move.
    pub fn is_pose_authoritative(self) -> bool {
        matches!(self, Self::Dynamic)
    }

    /// Whether the body participates in contact resolution as a movable body.
    pub fn is_movable(self) -> bool {
        !matches!(self, Self::Static)
    }
}

/// Which side is currently the authority for a body's pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoseOwnership {
    /// Gameplay sets the pose directly; physics only reads it.
    Gameplay,
    /// Physics simulates the pose and writes it back for rendering.
    Physics,
}

impl PoseOwnership {
    /// The ownership implied by a body kind.
    pub fn for_body_kind(kind: BodyKind) -> Self {
        match kind {
            BodyKind::Dynamic => Self::Physics,
            BodyKind::Kinematic | BodyKind::Static => Self::Gameplay,
        }
    }
}

/// Linear interpolation used for render-time pose smoothing.
pub trait Interpolate: Copy {
    /// Interpolates from `self` towards `other` by `alpha` in `0.0..=1.0`.
    fn interpolate(&self, other: &Self, alpha: f32) -> Self;
}

/// The last two poses of a physics body.
///
/// Rendering interpolates between them with the fixed-step alpha, so motion
/// stays smooth even when a frame simulates zero or several steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseHistory<P: Interpolate> {
    previous: P,
    current: P,
}

impl<P: Interpolate> PoseHistory<P> {
    /// Starts a history where both slots hold the same pose.
    pub fn new(pose: P) -> Self {
        Self {
            previous: pose,
            current: pose,
        }
    }

    /// The pose at the last completed step.
    pub fn current(&self) -> P {
        self.current
    }

    /// The pose at the step before that.
    pub fn previous(&self) -> P {
        self.previous
    }

    /// Records a new confirmed pose, shifting the old current into previous.
    pub fn push(&mut self, pose: P) {
        self.previous = self.current;
        self.current = pose;
    }

    /// Teleports: both slots become `pose`, so no interpolation trails behind.
    pub fn reset(&mut self, pose: P) {
        self.previous = pose;
        self.current = pose;
    }

    /// The pose to render at `alpha`, clamped to `0.0..=1.0`.
    pub fn interpolated(&self, alpha: f32) -> P {
        self.previous
            .interpolate(&self.current, alpha.clamp(0.0, 1.0))
    }
}

/// A 2D pose: position in metres and counter-clockwise rotation in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsPose2D {
    /// Position in metres.
    pub position: Point2<f32>,
    /// Counter-clockwise rotation in radians.
    pub rotation: f32,
}

impl Default for PhysicsPose2D {
    fn default() -> Self {
        Self::from_position(Point2::new(0.0, 0.0))
    }
}

impl PhysicsPose2D {
    /// Creates a 2D pose from position and rotation.
    pub fn new(position: Point2<f32>, rotation: f32) -> Self {
        Self { position, rotation }
    }

    /// Creates a 2D pose at `position` with zero rotation.
    pub fn from_position(position: Point2<f32>) -> Self {
        Self::new(position, 0.0)
    }
}

/// A 3D pose: position in metres and a unit quaternion rotation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsPose3D {
    /// Position in metres.
    pub position: Point3<f32>,
    /// Unit quaternion rotation.
    pub rotation: Quaternion<f32>,
}

impl PhysicsPose3D {
    /// Creates a 3D pose from position and rotation.
    pub fn new(position: Point3<f32>, rotation: Quaternion<f32>) -> Self {
        Self { position, rotation }
    }

    /// Creates a 3D pose at `position` with identity rotation.
    pub fn from_position(position: Point3<f32>) -> Self {
        Self::new(position, Quaternion::new(1.0, 0.0, 0.0, 0.0))
    }
}

impl Default for PhysicsPose3D {
    fn default() -> Self {
        Self::from_position(Point3::new(0.0, 0.0, 0.0))
    }
}

impl Interpolate for PhysicsPose2D {
    fn interpolate(&self, other: &Self, alpha: f32) -> Self {
        let delta = shortest_angle(self.rotation, other.rotation);
        Self {
            position: self.position + (other.position - self.position) * alpha,
            rotation: self.rotation + delta * alpha,
        }
    }
}

impl Interpolate for PhysicsPose3D {
    fn interpolate(&self, other: &Self, alpha: f32) -> Self {
        Self {
            position: self.position + (other.position - self.position) * alpha,
            rotation: self
                .rotation
                .normalize()
                .slerp(other.rotation.normalize(), alpha),
        }
    }
}

/// Signed shortest rotation from `from` to `to`, in `-PI..=PI`.
fn shortest_angle(from: f32, to: f32) -> f32 {
    let mut delta = (to - from) % std::f32::consts::TAU;
    if delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    } else if delta < -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    fn pose(position: Point2<f32>, rotation: f32) -> PhysicsPose2D {
        PhysicsPose2D::new(position, rotation)
    }

    #[test]
    fn body_kind_ownership() {
        assert_eq!(
            PoseOwnership::for_body_kind(BodyKind::Dynamic),
            PoseOwnership::Physics
        );
        assert_eq!(
            PoseOwnership::for_body_kind(BodyKind::Kinematic),
            PoseOwnership::Gameplay
        );
        assert_eq!(
            PoseOwnership::for_body_kind(BodyKind::Static),
            PoseOwnership::Gameplay
        );

        assert!(BodyKind::Dynamic.is_pose_authoritative());
        assert!(!BodyKind::Kinematic.is_pose_authoritative());
        assert!(!BodyKind::Static.is_movable());
        assert!(BodyKind::Kinematic.is_movable());
    }

    #[test]
    fn history_starts_stable() {
        let start = pose(Point2::new(1.0, 2.0), 0.0);
        let history = PoseHistory::new(start);

        assert_eq!(history.previous(), start);
        assert_eq!(history.current(), start);
        assert_eq!(history.interpolated(0.5), start);
    }

    #[test]
    fn push_shifts_the_previous_pose() {
        let a = pose(Point2::new(0.0, 0.0), 0.0);
        let b = pose(Point2::new(10.0, 0.0), 0.0);
        let mut history = PoseHistory::new(a);

        history.push(b);
        assert_eq!(history.previous(), a);
        assert_eq!(history.current(), b);
    }

    #[test]
    fn interpolation_is_bounded_by_the_history() {
        let a = pose(Point2::new(0.0, 0.0), 0.0);
        let b = pose(Point2::new(10.0, 0.0), 0.0);
        let mut history = PoseHistory::new(a);
        history.push(b);

        assert_eq!(history.interpolated(0.0).position.x, 0.0);
        assert_eq!(history.interpolated(1.0).position.x, 10.0);
        assert_close(history.interpolated(0.25).position.x, 2.5);

        // Out-of-range alphas are clamped rather than extrapolated.
        assert_eq!(history.interpolated(-1.0).position.x, 0.0);
        assert_eq!(history.interpolated(2.0).position.x, 10.0);
    }

    #[test]
    fn interpolation_takes_the_short_way_around() {
        use std::f32::consts::{PI, TAU};

        let start = pose(Point2::new(0.0, 0.0), PI - 0.1);
        let end = pose(Point2::new(0.0, 0.0), -PI + 0.1);

        let halfway = start.interpolate(&end, 0.5);
        // Crossing +/-PI, not unwinding through zero.
        assert!(
            halfway.rotation.abs() > PI - 0.2,
            "got {}",
            halfway.rotation
        );

        let end_of_turn = start.interpolate(&pose(Point2::new(0.0, 0.0), 0.0), 1.0);
        assert_close(end_of_turn.rotation % TAU, 0.0);
    }

    #[test]
    fn reset_removes_the_trail() {
        let mut history = PoseHistory::new(pose(Point2::new(0.0, 0.0), 0.0));
        history.push(pose(Point2::new(10.0, 0.0), 0.0));

        let target = pose(Point2::new(50.0, 0.0), 0.0);
        history.reset(target);

        assert_eq!(history.interpolated(0.5), target);
    }

    #[test]
    fn three_dimensional_poses_interpolate() {
        let start = PhysicsPose3D::from_position(Point3::new(0.0, 0.0, 0.0));
        let end = PhysicsPose3D::from_position(Point3::new(4.0, 0.0, 0.0));

        let midpoint = start.interpolate(&end, 0.5);
        assert_close(midpoint.position.x, 2.0);
        assert_close(midpoint.rotation.s, 1.0);

        let mut history = PoseHistory::new(start);
        history.push(end);
        assert_close(history.interpolated(0.5).position.x, 2.0);
    }

    #[test]
    fn three_dimensional_rotation_is_slerped() {
        use cgmath::Rotation3;
        use std::f32::consts::FRAC_PI_2;

        let start = PhysicsPose3D::default();
        let end = PhysicsPose3D::new(
            Point3::new(0.0, 0.0, 0.0),
            Quaternion::from_axis_angle(cgmath::Vector3::unit_y(), cgmath::Rad(FRAC_PI_2)),
        );

        let halfway = start.interpolate(&end, 0.5);
        let expected =
            Quaternion::from_axis_angle(cgmath::Vector3::unit_y(), cgmath::Rad(FRAC_PI_2 / 2.0));
        assert!(
            (halfway.rotation.s - expected.s).abs() < 1e-4,
            "expected {:?}, got {:?}",
            expected,
            halfway.rotation
        );
    }
}
