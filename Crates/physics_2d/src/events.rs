//! Collision and contact events for the 2D backend.
//!
//! Rapier reports events through an `&dyn EventHandler` while stepping. The
//! handler stores *raw collider pairs* behind a `Mutex`, and
//! [`PhysicsWorld2D`](crate::PhysicsWorld2D) resolves them to entities after
//! the step, when its handle maps are stable. That split keeps Rapier types
//! inside the backend and lets gameplay receive entities instead of colliders.
//!
//! Events describe the physics work of the most recent frame. The frame system
//! republishes them into [`Events<CollisionEvent2D>`](ignit_ecs::Events) and
//! [`Events<ContactEvent2D>`](ignit_ecs::Events) every frame, so a consumer
//! always sees at most one frame of events.

use std::sync::Mutex;

use ignit_ecs::Entity;
use ignit_physics::CollisionPhase;
use rapier2d::prelude::{
    ColliderHandle, ColliderSet, CollisionEvent, CollisionEventFlags, ContactPair, EventHandler,
    RigidBodySet, SoftBodySet, SoftBodyTearEvent,
};

/// Two entities started or stopped touching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CollisionEvent2D {
    /// One side of the pair.
    pub a: Entity,
    /// The other side of the pair.
    pub b: Entity,
    /// Started or stopped touching.
    pub phase: CollisionPhase,
    /// Whether at least one side is a sensor.
    pub sensor: bool,
}

impl CollisionEvent2D {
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
/// [`Collider2D::with_contact_force_events`](crate::Collider2D::with_contact_force_events).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactEvent2D {
    /// One side of the pair.
    pub a: Entity,
    /// The other side of the pair.
    pub b: Entity,
    /// Total contact force magnitude in newtons.
    pub total_force_magnitude: f32,
}

impl ContactEvent2D {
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

    /// Drains the collision events collected since the last call.
    pub(crate) fn drain_collisions(&self) -> Vec<PendingCollision> {
        let mut events = self
            .collisions
            .lock()
            .expect("collision event lock poisoned");
        std::mem::take(&mut *events)
    }

    /// Drains the contact force events collected since the last call.
    pub(crate) fn drain_contacts(&self) -> Vec<PendingContact> {
        let mut events = self.contacts.lock().expect("contact event lock poisoned");
        std::mem::take(&mut *events)
    }

    fn push_collision(&self, event: PendingCollision) {
        if let Ok(mut events) = self.collisions.lock() {
            events.push(event);
        }
    }

    fn push_contact(&self, event: PendingContact) {
        if let Ok(mut events) = self.contacts.lock() {
            events.push(event);
        }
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
        let (a, b, flags, phase) = match event {
            CollisionEvent::Started(a, b, flags) => (a, b, flags, CollisionPhase::Started),
            CollisionEvent::Stopped(a, b, flags) => (a, b, flags, CollisionPhase::Stopped),
        };

        self.push_collision(PendingCollision {
            a,
            b,
            phase,
            sensor: flags.contains(CollisionEventFlags::SENSOR),
        });
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        contact_pair: &ContactPair,
        total_force_magnitude: f32,
    ) {
        self.push_contact(PendingContact {
            a: contact_pair.collider1,
            b: contact_pair.collider2,
            total_force_magnitude,
        });
    }

    fn handle_soft_body_tear_event(&self, _soft_bodies: &SoftBodySet, _event: &SoftBodyTearEvent) {
        // Soft bodies are out of scope for v1.8.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(index: usize) -> Entity {
        Entity::new(index, 0)
    }

    #[test]
    fn collisions_locate_the_other_entity() {
        let event = CollisionEvent2D::new(entity(1), entity(2), CollisionPhase::Started, false);

        assert!(event.involves(entity(1)));
        assert!(event.involves(entity(2)));
        assert!(!event.involves(entity(3)));

        assert_eq!(event.other(entity(1)), Some(entity(2)));
        assert_eq!(event.other(entity(2)), Some(entity(1)));
        assert_eq!(event.other(entity(3)), None);
    }

    #[test]
    fn contacts_report_force() {
        let event = ContactEvent2D::new(entity(4), entity(5), 42.5);
        assert_eq!(event.total_force_magnitude, 42.5);
        assert!(event.involves(entity(5)));
        assert!(!event.involves(entity(6)));
    }

    #[test]
    fn collectors_start_empty() {
        let collector = CollisionEventCollector::new();
        assert!(collector.drain_collisions().is_empty());
        assert!(collector.drain_contacts().is_empty());
    }

    #[test]
    fn draining_empties_the_buffers() {
        let collector = CollisionEventCollector::new();
        collector.push_collision(PendingCollision {
            a: ColliderHandle::from_raw_parts(0, 0),
            b: ColliderHandle::from_raw_parts(1, 0),
            phase: CollisionPhase::Started,
            sensor: false,
        });
        collector.push_contact(PendingContact {
            a: ColliderHandle::from_raw_parts(0, 0),
            b: ColliderHandle::from_raw_parts(1, 0),
            total_force_magnitude: 3.0,
        });

        assert_eq!(collector.drain_collisions().len(), 1);
        assert_eq!(collector.drain_contacts().len(), 1);
        assert!(collector.drain_collisions().is_empty());
        assert!(collector.drain_contacts().is_empty());
    }

    #[test]
    fn collector_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CollisionEventCollector>();
    }
}
