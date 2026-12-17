//! Shared query filters and results.
//!
//! The geometry of a query (a ray, a shape, a point) is dimension-specific and
//! lives in the backend crates. What the two dimensions agree on is the filter
//! and the shape of a hit, and that is what this module defines.

use crate::handles::PhysicsHandle;
use crate::layers::CollisionLayers;

/// Narrows which colliders a query may observe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryFilter {
    /// Only colliders whose layers interact with this one are considered.
    ///
    /// The default is [`CollisionLayers::ALL`], which accepts everything.
    pub layers: CollisionLayers,
    /// A handle to ignore, typically the querying body itself.
    pub exclude: Option<PhysicsHandle>,
    /// Whether sensors are reported.
    pub include_sensors: bool,
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            layers: CollisionLayers::ALL,
            exclude: None,
            include_sensors: true,
        }
    }
}

impl QueryFilter {
    /// A filter that accepts every layer and no exclusions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ignores `handle`, e.g. the body the query was cast from.
    pub fn excluding(mut self, handle: PhysicsHandle) -> Self {
        self.exclude = Some(handle);
        self
    }

    /// Restricts the query to colliders interacting with `layers`.
    pub fn with_layers(mut self, layers: CollisionLayers) -> Self {
        self.layers = layers;
        self
    }

    /// Whether sensors are reported.
    pub fn with_sensors(mut self, include_sensors: bool) -> Self {
        self.include_sensors = include_sensors;
        self
    }

    /// Whether `handle` with `layers` passes this filter.
    ///
    /// Backends call this before reporting a hit, so filtering stays identical
    /// between 2D and 3D.
    pub fn allows(&self, handle: PhysicsHandle, layers: CollisionLayers, is_sensor: bool) -> bool {
        if self.exclude == Some(handle) {
            return false;
        }
        if is_sensor && !self.include_sensors {
            return false;
        }
        self.layers.interacts_with(&layers)
    }
}

/// A collider found by a query.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QueryHit {
    /// The collider that was hit.
    pub handle: PhysicsHandle,
    /// Distance from the query origin, in metres.
    pub distance: f32,
}

impl QueryHit {
    /// Creates a query hit for `handle` at `distance` metres from the origin.
    pub fn new(handle: PhysicsHandle, distance: f32) -> Self {
        Self { handle, distance }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle(raw: u32) -> PhysicsHandle {
        PhysicsHandle::from_raw(raw)
    }

    #[test]
    fn default_filter_accepts_everything() {
        let filter = QueryFilter::new();
        assert!(filter.allows(handle(1), CollisionLayers::ALL, false));
        assert!(filter.allows(handle(1), CollisionLayers::ALL, true));
    }

    #[test]
    fn excluded_handles_are_rejected() {
        let filter = QueryFilter::new().excluding(handle(1));
        assert!(!filter.allows(handle(1), CollisionLayers::ALL, false));
        assert!(filter.allows(handle(2), CollisionLayers::ALL, false));
    }

    #[test]
    fn sensors_can_be_filtered_out() {
        let filter = QueryFilter::new().with_sensors(false);
        assert!(!filter.allows(handle(1), CollisionLayers::ALL, true));
        assert!(filter.allows(handle(1), CollisionLayers::ALL, false));
    }

    #[test]
    fn layers_narrow_the_query() {
        let only_walls = CollisionLayers::new(CollisionLayers::bit(1), CollisionLayers::bit(1));
        let filter = QueryFilter::new().with_layers(only_walls);

        let wall = CollisionLayers::new(CollisionLayers::bit(1), CollisionLayers::bit(1));
        let player = CollisionLayers::new(CollisionLayers::bit(0), CollisionLayers::bit(0));

        assert!(filter.allows(handle(1), wall, false));
        assert!(!filter.allows(handle(2), player, false));
    }

    #[test]
    fn hits_keep_handle_and_distance() {
        let hit = QueryHit::new(handle(9), 3.5);
        assert_eq!(hit.handle, handle(9));
        assert_eq!(hit.distance, 3.5);
    }
}
