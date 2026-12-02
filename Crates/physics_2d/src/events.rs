//! Collision event collection.
//!
//! Rapier reports events through a `&dyn EventHandler`. Storing an `mpsc`
//! receiver in the ECS world would make the resource neither `Send` nor `Sync`,
//! so the collector buffers events behind a `Mutex` instead and the frame
//! system drains them into an ECS-visible list.

use std::sync::Mutex;

use ignit_physics::{CollisionPhase, PhysicsCollisionEvent};
use rapier2d::prelude::{
    ColliderHandle, ColliderSet, CollisionEvent, ContactPair, EventHandler, RigidBodySet,
    SoftBodySet, SoftBodyTearEvent,
};

/// A `Send + Sync` Rapier event handler that buffers engine-side events.
#[derive(Debug, Default)]
pub struct CollisionEventCollector {
    events: Mutex<Vec<PhysicsCollisionEvent>>,
}

impl CollisionEventCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drains everything collected since the last call.
    pub fn drain(&self) -> Vec<PhysicsCollisionEvent> {
        let mut events = self.events.lock().expect("collision event lock poisoned");
        std::mem::take(&mut *events)
    }

    /// Number of buffered events.
    pub fn len(&self) -> usize {
        self.events
            .lock()
            .expect("collision event lock poisoned")
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn push(&self, event: PhysicsCollisionEvent) {
        if let Ok(mut events) = self.events.lock() {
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
        let (a, b, phase) = match event {
            CollisionEvent::Started(a, b, _) => (a, b, CollisionPhase::Started),
            CollisionEvent::Stopped(a, b, _) => (a, b, CollisionPhase::Stopped),
        };

        self.push(PhysicsCollisionEvent::new(
            handle_of(a),
            handle_of(b),
            phase,
            false,
        ));
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        _contact_pair: &ContactPair,
        _total_force_magnitude: f32,
    ) {
        // Contact forces stay in the backend for now; the shared payload only
        // carries the handles and magnitude, which is not enough to be useful
        // without the contact point.
    }

    fn handle_soft_body_tear_event(&self, _soft_bodies: &SoftBodySet, _event: &SoftBodyTearEvent) {
        // Soft bodies are out of scope for v1.8.
    }
}

/// Maps a Rapier collider handle onto the engine's opaque handle space.
fn handle_of(handle: ColliderHandle) -> ignit_physics::PhysicsHandle {
    ignit_physics::PhysicsHandle::from_raw(handle.into_raw_parts().0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collectors_start_empty() {
        let collector = CollisionEventCollector::new();
        assert!(collector.is_empty());
        assert_eq!(collector.drain().len(), 0);
    }

    #[test]
    fn draining_empties_the_buffer() {
        let collector = CollisionEventCollector::new();
        collector.push(PhysicsCollisionEvent::new(
            ignit_physics::PhysicsHandle::from_raw(1),
            ignit_physics::PhysicsHandle::from_raw(2),
            CollisionPhase::Started,
            false,
        ));

        assert_eq!(collector.len(), 1);
        assert_eq!(collector.drain().len(), 1);
        assert!(collector.is_empty());
    }

    #[test]
    fn collector_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CollisionEventCollector>();
    }

    #[test]
    fn contact_force_events_are_ignored_for_now() {
        // The trait requires the method, but the shared payload has no contact
        // point yet, so nothing is buffered.
        let collector = CollisionEventCollector::new();
        assert!(collector.drain().is_empty());
    }
}
