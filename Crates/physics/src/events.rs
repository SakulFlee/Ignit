//! Collision event payloads shared by both backends.
//!
//! The types here are Rapier-free and dimension-free: they name the two
//! participating handles and what happened. Dimension-specific contact details
//! (points, normals) stay in the backend crates.

use crate::handles::PhysicsHandle;

/// Whether two bodies started or stopped touching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CollisionPhase {
    /// The pair began intersecting this step.
    Started,
    /// The pair stopped intersecting this step.
    Stopped,
}

/// A collision between two bodies or colliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PhysicsCollisionEvent {
    /// One side of the pair.
    pub a: PhysicsHandle,
    /// The other side of the pair.
    pub b: PhysicsHandle,
    /// Started or stopped touching.
    pub phase: CollisionPhase,
    /// Whether at least one side is a sensor.
    pub sensor: bool,
}

impl PhysicsCollisionEvent {
    /// Creates a collision event for the pair `a`/`b`.
    pub fn new(a: PhysicsHandle, b: PhysicsHandle, phase: CollisionPhase, sensor: bool) -> Self {
        Self {
            a,
            b,
            phase,
            sensor,
        }
    }

    /// Whether either side of the pair is `handle`.
    pub fn involves(&self, handle: PhysicsHandle) -> bool {
        self.a == handle || self.b == handle
    }

    /// The other side of the pair, if `handle` is one of them.
    pub fn other(&self, handle: PhysicsHandle) -> Option<PhysicsHandle> {
        if self.a == handle {
            Some(self.b)
        } else if self.b == handle {
            Some(self.a)
        } else {
            None
        }
    }
}

/// A sustained contact with a force above the reporting threshold.
///
/// Kept dimension-free so it can be shared; use it to drive impact sounds or
/// damage without reaching for backend types.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsContactEvent {
    /// One side of the contact pair.
    pub a: PhysicsHandle,
    /// The other side of the contact pair.
    pub b: PhysicsHandle,
    /// Total contact force magnitude in newtons.
    pub total_force_magnitude: f32,
}

impl PhysicsContactEvent {
    /// Creates a contact event for the pair `a`/`b` with the given force.
    pub fn new(a: PhysicsHandle, b: PhysicsHandle, total_force_magnitude: f32) -> Self {
        Self {
            a,
            b,
            total_force_magnitude,
        }
    }

    /// Whether either side of the contact pair is `handle`.
    pub fn involves(&self, handle: PhysicsHandle) -> bool {
        self.a == handle || self.b == handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle(raw: u32) -> PhysicsHandle {
        PhysicsHandle::from_raw(raw)
    }

    #[test]
    fn collision_events_locate_the_other_side() {
        let event =
            PhysicsCollisionEvent::new(handle(1), handle(2), CollisionPhase::Started, false);

        assert!(event.involves(handle(1)));
        assert!(event.involves(handle(2)));
        assert!(!event.involves(handle(3)));

        assert_eq!(event.other(handle(1)), Some(handle(2)));
        assert_eq!(event.other(handle(2)), Some(handle(1)));
        assert_eq!(event.other(handle(3)), None);
    }

    #[test]
    fn contact_events_report_force() {
        let event = PhysicsContactEvent::new(handle(4), handle(5), 42.5);
        assert_eq!(event.total_force_magnitude, 42.5);
        assert!(event.involves(handle(5)));
        assert!(!event.involves(handle(6)));
    }
}
