//! Collision and contact events for the 3D backend.
//!
//! Rapier reports events through an `&dyn EventHandler` while stepping. The
//! handler stores *raw collider pairs* behind a `Mutex`, and
//! [`PhysicsWorld3D`](crate::PhysicsWorld3D) resolves them to entities after
//! the step, when its handle maps are stable. That split keeps Rapier types
//! inside the backend and lets gameplay receive entities instead of colliders.
//!
//! Events describe the physics work of the most recent frame. The frame system
//! republishes them into [`Events<CollisionEvent3D>`](ignit_ecs::Events) and
//! [`Events<ContactEvent3D>`](ignit_ecs::Events) every frame, so a consumer
//! always sees at most one frame of events.

use std::sync::Mutex;

use ignit_ecs::Entity;
use ignit_physics::CollisionPhase;
use rapier3d::prelude::{
    ColliderHandle, ColliderSet, CollisionEvent, CollisionEventFlags, ContactPair, EventHandler,
    RigidBodySet, SoftBodySet, SoftBodyTearEvent,
};

/// Two entities started or stopped touching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CollisionEvent3D {
    /// One side of the pair.
    pub a: Entity,
    /// The other side of the pair.
    pub b: Entity,
    /// Started or stopped touching.
    pub phase: CollisionPhase,
    /// Whether at least one side is a sensor.
    pub sensor: bool,
}

impl CollisionEvent3D {
    /// Creates a collision event for the pair `(a, b)`.
    pub fn new(a: Entity, b: Entity, phase: CollisionPhase, sensor: bool) -> Self {
        Self {
            a,
            b,
            phase,
            sensor,
        }
    }

    /// Whether the pair involves `entity`.
    pub fn involves(&self, entity: Entity) -> bool {
        self.a == entity || self.b == entity
    }

    /// The other side of the pair, if `entity` is one of them.
    pub fn other(&self, entity: Entity) -> Option<Entity> {
        if self.a == entity {
            Some(self.b)
        } else if self.b == entity {
            Some(self.a)
        } else {
            None
        }
    }
}

/// A sustained contact above the collider's force threshold.
///
/// Rapier only reports these for colliders built with
/// [`Collider3D::with_contact_force_events`](crate::Collider3D::with_contact_force_events).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactEvent3D {
    /// One side of the pair.
    pub a: Entity,
    /// The other side of the pair.
    pub b: Entity,
    /// Total contact force magnitude in newtons.
    pub total_force_magnitude: f32,
}

impl ContactEvent3D {
    /// Creates a contact event for the pair `(a, b)` with the given force.
    pub fn new(a: Entity, b: Entity, total_force_magnitude: f32) -> Self {
        Self {
            a,
            b,
            total_force_magnitude,
        }
    }

    /// Whether the pair involves `entity`.
    pub fn involves(&self, entity: Entity) -> bool {
        self.a == entity || self.b == entity
    }
}

/// A collision waiting to be resolved to entities.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PendingCollision {
    pub(crate) a: ColliderHandle,
    pub(crate) b: ColliderHandle,
    pub(crate) phase: CollisionPhase,
    pub(crate) sensor: bool,
}

/// A contact force waiting to be resolved to entities.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PendingContact {
    pub(crate) a: ColliderHandle,
    pub(crate) b: ColliderHandle,
    pub(crate) total_force_magnitude: f32,
}

/// A `Send + Sync` Rapier event handler that buffers raw events.
pub(crate) struct CollisionEventCollector {
    collisions: Mutex<Vec<PendingCollision>>,
    contacts: Mutex<Vec<PendingContact>>,
}

impl Default for CollisionEventCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl CollisionEventCollector {
    pub(crate) fn new() -> Self {
        Self {
            collisions: Mutex::new(Vec::new()),
            contacts: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn drain_collisions(&self) -> Vec<PendingCollision> {
        let mut guard = self.collisions.lock().expect("collision events poisoned");
        std::mem::take(&mut *guard)
    }

    pub(crate) fn drain_contacts(&self) -> Vec<PendingContact> {
        let mut guard = self.contacts.lock().expect("contact events poisoned");
        std::mem::take(&mut *guard)
    }
}

impl EventHandler for CollisionEventCollector {
    fn handle_collision_event(
        &self,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        event: CollisionEvent,
        _contact_pair: Option<&ContactPair>,
    ) {
        let (a, b, phase, sensor) = match event {
            CollisionEvent::Started(a, b, flags) => (
                a,
                b,
                CollisionPhase::Started,
                flags.contains(CollisionEventFlags::SENSOR),
            ),
            CollisionEvent::Stopped(a, b, flags) => (
                a,
                b,
                CollisionPhase::Stopped,
                flags.contains(CollisionEventFlags::SENSOR),
            ),
        };

        if let Ok(mut guard) = self.collisions.lock() {
            guard.push(PendingCollision {
                a,
                b,
                phase,
                sensor,
            });
        }
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        contact_pair: &ContactPair,
        total_force_magnitude: f32,
    ) {
        if let Ok(mut guard) = self.contacts.lock() {
            guard.push(PendingContact {
                a: contact_pair.collider1,
                b: contact_pair.collider2,
                total_force_magnitude,
            });
        }
    }

    fn handle_soft_body_tear_event(&self, _soft_bodies: &SoftBodySet, _event: &SoftBodyTearEvent) {
        // Soft bodies are out of scope for v1.8.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_name_both_entities() {
        let a = Entity::new(1, 0);
        let b = Entity::new(2, 0);
        let event = CollisionEvent3D::new(a, b, CollisionPhase::Started, true);

        assert!(event.involves(a));
        assert!(event.involves(b));
        assert_eq!(event.other(a), Some(b));
        assert_eq!(event.other(b), Some(a));
        assert_eq!(event.other(Entity::new(3, 0)), None);
    }

    #[test]
    fn contact_events_carry_force() {
        let event = ContactEvent3D::new(Entity::new(1, 0), Entity::new(2, 0), 12.5);
        assert_eq!(event.total_force_magnitude, 12.5);
        assert!(event.involves(Entity::new(1, 0)));
    }
}
