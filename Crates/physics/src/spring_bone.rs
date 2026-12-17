//! Synthetic spring-bone simulation for VRM-style secondary motion.
//!
//! VRM spring bones are **not** Rapier rigid bodies. They are lightweight joint
//! chains that follow an animated anchor and collide with spheres and capsules.
//! This module provides the deterministic collision and integration math so a
//! future VRM runtime (tracked by #1366) can reuse it without pulling Rapier
//! into the animation path.
//!
//! The model is intentionally small:
//!
//! - a chain of joints with rest positions and fixed bone lengths,
//! - Verlet-style integration with gravity and drag,
//! - a stiffness pull towards the rest pose,
//! - sphere and capsule colliders.
//!
//! Callers update the root (`set_joint_position`) to follow the animation, then
//! call [`SpringBoneChain::step`]. The solver keeps the root fixed and lets the
//! rest of the chain lag behind.

use cgmath::{InnerSpace, Point3, Vector3};

/// A sphere or capsule that spring-bone joints collide with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringBoneCollider {
    /// Sphere centre, or the head of a capsule.
    pub center: Point3<f32>,
    /// Capsule tail. `None` makes this a sphere.
    pub tail: Option<Point3<f32>>,
    /// Collider radius in metres.
    pub radius: f32,
}

impl SpringBoneCollider {
    /// Creates a sphere collider centered at `center`.
    pub fn sphere(center: Point3<f32>, radius: f32) -> Self {
        Self {
            center,
            tail: None,
            radius: radius.max(0.0),
        }
    }

    /// Creates a capsule collider spanning `head` to `tail`.
    pub fn capsule(head: Point3<f32>, tail: Point3<f32>, radius: f32) -> Self {
        Self {
            center: head,
            tail: Some(tail),
            radius: radius.max(0.0),
        }
    }

    /// The closest point on the collider's spine to `point`.
    fn spine_point(&self, point: Point3<f32>) -> Point3<f32> {
        let Some(tail) = self.tail else {
            return self.center;
        };

        let segment = tail - self.center;
        let length_squared = segment.magnitude2();
        if length_squared <= f32::EPSILON {
            return self.center;
        }

        let t = ((point - self.center).dot(segment) / length_squared).clamp(0.0, 1.0);
        self.center + segment * t
    }

    /// Pushes `point` out of the collider, leaving `joint_radius` clearance.
    pub fn resolve(&self, point: Point3<f32>, joint_radius: f32) -> Point3<f32> {
        let spine = self.spine_point(point);
        let offset = point - spine;
        let distance = offset.magnitude();
        let minimum = self.radius + joint_radius.max(0.0);
        if distance >= minimum {
            return point;
        }

        if distance <= f32::EPSILON {
            // Degenerate case: push along +Y rather than dividing by zero.
            return spine + Vector3::new(0.0, minimum, 0.0);
        }

        spine + offset / distance * minimum
    }
}

/// A simulated joint in a spring-bone chain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringBoneJoint {
    /// The pose this joint returns to when stiffness is applied.
    pub rest_position: Point3<f32>,
    /// Current simulation position.
    pub position: Point3<f32>,
    /// Previous simulation position, used for Verlet integration.
    previous: Point3<f32>,
}

impl SpringBoneJoint {
    fn new(position: Point3<f32>) -> Self {
        Self {
            rest_position: position,
            position,
            previous: position,
        }
    }
}

/// A secondary-motion chain.
///
/// Call [`from_rest_positions`](Self::from_rest_positions) to build the chain,
/// move the root with [`set_joint_position`](Self::set_joint_position) as the
/// animation advances, and call [`step`](Self::step) each frame with optional
/// [`SpringBoneCollider`]s.
///
/// ```
/// use cgmath::{InnerSpace, Point3};
/// use ignit_physics::SpringBoneChain;
///
/// let mut chain = SpringBoneChain::from_rest_positions([
///     Point3::new(0.0, 1.0, 0.0),
///     Point3::new(0.5, 1.0, 0.0),
/// ])
/// .with_gravity(cgmath::Vector3::new(0.0, -9.81, 0.0))
/// .with_stiffness(0.0);
///
/// for _ in 0..60 {
///     chain.step(1.0 / 60.0, &[]);
/// }
///
/// let root = chain.joints[0].position;
/// let tip = chain.joints[1].position;
/// assert!((tip - root).magnitude() > 0.49);
/// assert!(tip.y < 1.0);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct SpringBoneChain {
    /// Joints ordered from root to tip.
    pub joints: Vec<SpringBoneJoint>,
    /// Gravity in metres per second squared.
    pub gravity: Vector3<f32>,
    /// Pull towards the rest pose, clamped to `0.0..=1.0` per step.
    pub stiffness: f32,
    /// Fraction of Verlet displacement removed each step, `0.0..=1.0`.
    pub drag: f32,
    /// Per-joint collision radius.
    pub joint_radius: f32,
    rest_lengths: Vec<f32>,
}

impl SpringBoneChain {
    /// Builds a chain from world-space rest positions.
    ///
    /// The first joint is the root and is expected to be driven by animation.
    pub fn from_rest_positions(positions: impl IntoIterator<Item = Point3<f32>>) -> Self {
        let joints: Vec<_> = positions.into_iter().map(SpringBoneJoint::new).collect();
        let rest_lengths = joints
            .windows(2)
            .map(|pair| (pair[1].rest_position - pair[0].rest_position).magnitude())
            .collect();

        Self {
            joints,
            gravity: Vector3::new(0.0, -9.81, 0.0),
            stiffness: 0.2,
            drag: 0.1,
            joint_radius: 0.02,
            rest_lengths,
        }
    }

    /// Sets the gravity vector applied to the chain.
    pub fn with_gravity(mut self, gravity: Vector3<f32>) -> Self {
        self.gravity = gravity;
        self
    }

    /// Sets the rest-pose stiffness, clamped to `0.0..=1.0`.
    pub fn with_stiffness(mut self, stiffness: f32) -> Self {
        self.stiffness = stiffness.clamp(0.0, 1.0);
        self
    }

    /// Sets the velocity drag, clamped to `0.0..=1.0`.
    pub fn with_drag(mut self, drag: f32) -> Self {
        self.drag = drag.clamp(0.0, 1.0);
        self
    }

    /// Sets the collision radius of each joint.
    pub fn with_joint_radius(mut self, radius: f32) -> Self {
        self.joint_radius = radius.max(0.0);
        self
    }

    /// Number of joints in the chain.
    pub fn len(&self) -> usize {
        self.joints.len()
    }

    /// Whether the chain has no joints.
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    /// Current joint positions, root first.
    pub fn positions(&self) -> impl Iterator<Item = Point3<f32>> + '_ {
        self.joints.iter().map(|joint| joint.position)
    }

    /// Moves a joint and its rest pose together. Used to drive the root.
    pub fn set_joint_position(&mut self, index: usize, position: Point3<f32>) {
        let Some(joint) = self.joints.get_mut(index) else {
            return;
        };
        joint.position = position;
        joint.previous = position;
        joint.rest_position = position;
    }

    /// Displaces a joint without also moving its rest pose.
    ///
    /// The next step sees this as velocity, so gravity, drag, stiffness, and
    /// collider response can be tested in isolation.
    pub fn displace_joint(&mut self, index: usize, displacement: Vector3<f32>) {
        let Some(joint) = self.joints.get_mut(index) else {
            return;
        };
        joint.position += displacement;
        joint.previous = joint.position - displacement;
    }

    /// Returns every joint to its rest pose with no velocity.
    pub fn reset_to_rest(&mut self) {
        for joint in &mut self.joints {
            joint.position = joint.rest_position;
            joint.previous = joint.rest_position;
        }
    }

    /// Advances the chain by `dt` seconds.
    ///
    /// The root joint is held in place; the caller is responsible for moving it
    /// with the animation. Length constraints and collisions are relaxed with
    /// two iterations so contacts do not fight the bone lengths.
    pub fn step(&mut self, dt: f32, colliders: &[SpringBoneCollider]) {
        if !dt.is_finite() || dt <= 0.0 || self.joints.len() < 2 {
            return;
        }

        let drag = 1.0 - self.drag.clamp(0.0, 1.0);
        let stiffness = self.stiffness.clamp(0.0, 1.0);
        let gravity_step = self.gravity * (dt * dt);

        for joint in self.joints.iter_mut().skip(1) {
            let displacement = joint.position - joint.previous;
            joint.previous = joint.position;

            let mut next = joint.position + displacement * drag + gravity_step;
            next += (joint.rest_position - next) * stiffness;
            joint.position = next;
        }

        for _ in 0..2 {
            self.constrain_lengths();
            for collider in colliders {
                for joint in self.joints.iter_mut().skip(1) {
                    joint.position = collider.resolve(joint.position, self.joint_radius);
                }
            }
        }

        // The root is kinematic: animation owns it. Keep it exactly where the
        // caller put it even if the constraint pass touched it.
        let root = self.joints[0].position;
        self.joints[0].previous = root;
    }

    fn constrain_lengths(&mut self) {
        // The root does not move, so walk outward from it and pull each child
        // onto the sphere defined by the previous joint's rest length.
        for index in 1..self.joints.len() {
            let parent = self.joints[index - 1].position;
            let current = self.joints[index].position;
            let rest_length = self.rest_lengths[index - 1];
            let offset = current - parent;
            let length = offset.magnitude();

            self.joints[index].position = if length <= f32::EPSILON {
                // Pick a stable direction when the joints coincide.
                parent + Vector3::new(0.0, rest_length, 0.0)
            } else {
                parent + offset / length * rest_length
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn horizontal_chain() -> SpringBoneChain {
        SpringBoneChain::from_rest_positions([
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ])
    }

    #[test]
    fn a_chain_hangs_under_gravity() {
        let mut chain = horizontal_chain()
            .with_gravity(Vector3::new(0.0, -9.81, 0.0))
            .with_stiffness(0.0);
        for _ in 0..240 {
            chain.step(1.0 / 60.0, &[]);
        }

        let tip = chain.joints.last().unwrap().position;
        assert!(tip.y < -0.2, "the chain did not droop: {tip:?}");
        // Bone lengths are preserved.
        for index in 1..chain.len() {
            let length =
                (chain.joints[index].position - chain.joints[index - 1].position).magnitude();
            assert!((length - 0.5).abs() < 1e-3);
        }
    }

    #[test]
    fn stiffness_returns_a_displaced_joint_towards_rest() {
        let mut soft = horizontal_chain()
            .with_gravity(Vector3::new(0.0, 0.0, 0.0))
            .with_stiffness(0.0);
        soft.displace_joint(1, Vector3::new(0.0, -0.5, 0.0));

        let mut stiff = soft.clone();
        stiff.stiffness = 1.0;

        soft.step(1.0 / 60.0, &[]);
        stiff.step(1.0 / 60.0, &[]);

        let soft_y = soft.joints[1].position.y;
        let stiff_y = stiff.joints[1].position.y;
        // The length constraint keeps the joint on a radius-0.5 circle; the
        // stiffness setting decides whether it stays there or is pulled home.
        assert!(soft_y < -0.3, "soft chain recovered too much: {soft_y}");
        assert!(stiff_y > -0.1, "stiff chain did not recover: {stiff_y}");
    }

    #[test]
    fn drag_reduces_free_motion() {
        let mut loose = horizontal_chain()
            .with_gravity(Vector3::new(0.0, 0.0, 0.0))
            .with_stiffness(0.0)
            .with_drag(0.0);
        loose.displace_joint(1, Vector3::new(0.0, -0.1, 0.0));

        let mut damped = loose.clone();
        damped.drag = 0.9;

        loose.step(1.0 / 60.0, &[]);
        damped.step(1.0 / 60.0, &[]);

        assert!(
            loose.joints[1].position.y < damped.joints[1].position.y,
            "drag did not damp motion: loose {}, damped {}",
            loose.joints[1].position.y,
            damped.joints[1].position.y
        );
    }

    #[test]
    fn a_sphere_pushes_a_joint_out() {
        let mut chain = horizontal_chain()
            .with_gravity(Vector3::new(0.0, 0.0, 0.0))
            .with_stiffness(0.0)
            .with_joint_radius(0.05);
        let collider = SpringBoneCollider::sphere(Point3::new(0.5, 0.1, 0.0), 0.2);

        for _ in 0..60 {
            chain.step(1.0 / 60.0, &[collider]);
        }

        let joint = chain.joints[1].position;
        let distance = (joint - collider.center).magnitude();
        assert!(
            distance >= 0.2 + 0.05 - 1e-3,
            "joint {joint:?} is inside the sphere: {distance}"
        );
    }

    #[test]
    fn a_capsule_pushes_a_joint_out() {
        let mut chain = horizontal_chain()
            .with_gravity(Vector3::new(0.0, 0.0, 0.0))
            .with_stiffness(0.0)
            .with_joint_radius(0.05);
        let collider = SpringBoneCollider::capsule(
            Point3::new(0.4, 0.0, 0.0),
            Point3::new(0.6, 0.0, 0.0),
            0.15,
        );

        for _ in 0..60 {
            chain.step(1.0 / 60.0, &[collider]);
        }

        let joint = chain.joints[1].position;
        // The closest point on the capsule spine is between its ends.
        let spine = Point3::new(joint.x.clamp(0.4, 0.6), 0.0, 0.0);
        let distance = (joint - spine).magnitude();
        assert!(
            distance >= 0.15 + 0.05 - 1e-3,
            "joint {joint:?} is inside the capsule: {distance}"
        );
    }

    #[test]
    fn the_root_stays_where_animation_puts_it() {
        let mut chain = horizontal_chain();
        let anchor = Point3::new(3.0, 2.0, 1.0);
        chain.set_joint_position(0, anchor);
        for _ in 0..60 {
            chain.step(1.0 / 60.0, &[]);
        }
        assert_eq!(chain.joints[0].position, anchor);
    }

    #[test]
    fn invalid_timesteps_are_ignored() {
        let mut chain = horizontal_chain();
        let before = chain.joints[1].position;
        chain.step(0.0, &[]);
        chain.step(f32::NAN, &[]);
        assert_eq!(chain.joints[1].position, before);
    }
}
