//! Scene-query results for the 2D backend.
//!
//! Queries are geometry-in and entities-out: a ray, a point, or a shape goes in,
//! and a hit names the ECS entity instead of a Rapier collider. Rapier types
//! never leave [`PhysicsWorld2D`](crate::PhysicsWorld2D).
//!
//! Filters live in [`ignit_physics::QueryFilter`] so both dimensions agree on
//! what a query is allowed to observe.

use cgmath::{Point2, Vector2};
use ignit_ecs::Entity;
use ignit_physics::PhysicsHandle;

/// A point hit: the closest surface point along a ray or shape sweep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit2D {
    /// The entity that owns the collider that was hit.
    pub entity: Entity,
    /// The physics handle of that entity.
    pub handle: PhysicsHandle,
    /// How far the query travelled before touching, in metres.
    pub distance: f32,
    /// The contact point in world space.
    pub point: Point2<f32>,
    /// The surface normal at `point`, pointing away from the hit surface.
    pub normal: Vector2<f32>,
}

/// The closest point on a collider to a query point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointProjection2D {
    /// The entity that owns the collider.
    pub entity: Entity,
    /// The physics handle of that entity.
    pub handle: PhysicsHandle,
    /// The closest surface point, in world space.
    pub point: Point2<f32>,
    /// Distance from the query point to `point`, in metres.
    pub distance: f32,
    /// Whether the query point was inside the collider.
    pub is_inside: bool,
}

/// A collider that overlaps a query point or shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Intersection2D {
    /// The entity that owns the overlapping collider.
    pub entity: Entity,
    /// The physics handle of that entity.
    pub handle: PhysicsHandle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_keep_the_entity_and_geometry() {
        let hit = Hit2D {
            entity: Entity::new(7, 0),
            handle: PhysicsHandle::from_raw(3),
            distance: 2.5,
            point: Point2::new(1.0, 2.0),
            normal: Vector2::new(0.0, 1.0),
        };

        assert_eq!(hit.entity, Entity::new(7, 0));
        assert_eq!(hit.handle, PhysicsHandle::from_raw(3));
        assert_eq!(hit.point, Point2::new(1.0, 2.0));
    }

    #[test]
    fn intersections_are_comparable() {
        let intersection = Intersection2D {
            entity: Entity::new(1, 0),
            handle: PhysicsHandle::from_raw(1),
        };
        assert_eq!(intersection, intersection);
    }
}
