//! Collision layers.
//!
//! A layer is two 32-bit masks: what the object **is** (memberships) and what
//! it **collides with** (filters). Two objects interact only when each one's
//! membership is accepted by the other's filter, so filtering is symmetric:
//! one object refusing the other is enough to disable the pair.

/// Membership and filter masks for a collider or body.
///
/// ```
/// use ignit_physics::CollisionLayers;
///
/// let player = CollisionLayers::new(0b0001, 0b0010);
/// let walls = CollisionLayers::new(0b0010, 0b0001);
/// let ghosts = CollisionLayers::new(0b0100, 0b0010);
///
/// assert!(player.interacts_with(&walls));
/// assert!(!player.interacts_with(&ghosts));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CollisionLayers {
    memberships: u32,
    filters: u32,
}

impl CollisionLayers {
    /// Interacts with everything in both directions.
    pub const ALL: Self = Self {
        memberships: u32::MAX,
        filters: u32::MAX,
    };

    /// Interacts with nothing.
    pub const NONE: Self = Self {
        memberships: 0,
        filters: 0,
    };

    /// Builds a layer from membership and filter masks.
    pub const fn new(memberships: u32, filters: u32) -> Self {
        Self {
            memberships,
            filters,
        }
    }

    /// A layer that belongs to `memberships` but collides with nothing.
    pub const fn sensor(memberships: u32) -> Self {
        Self {
            memberships,
            filters: 0,
        }
    }

    /// The bit for layer index `index` (`0..32`).
    ///
    /// Indexes outside that range produce `0`.
    pub const fn bit(index: u32) -> u32 {
        if index < 32 { 1 << index } else { 0 }
    }

    /// The membership bitmask describing what this layer is.
    pub const fn memberships(self) -> u32 {
        self.memberships
    }

    /// The filter bitmask describing what this layer collides with.
    pub const fn filters(self) -> u32 {
        self.filters
    }

    /// Replaces the membership mask while keeping the filter mask.
    pub const fn with_memberships(self, memberships: u32) -> Self {
        Self {
            memberships,
            filters: self.filters,
        }
    }

    /// Replaces the filter mask while keeping the membership mask.
    pub const fn with_filters(self, filters: u32) -> Self {
        Self {
            memberships: self.memberships,
            filters,
        }
    }

    /// Whether both directions accept each other.
    pub const fn interacts_with(&self, other: &Self) -> bool {
        (self.memberships & other.filters) != 0 && (other.memberships & self.filters) != 0
    }

    /// Whether this layer accepts `other`'s membership.
    ///
    /// Asymmetric on purpose: useful for queries that only care one way.
    pub const fn accepts(&self, other: &Self) -> bool {
        (other.memberships & self.filters) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER: CollisionLayers =
        CollisionLayers::new(CollisionLayers::bit(0), CollisionLayers::bit(1));
    const WALL: CollisionLayers =
        CollisionLayers::new(CollisionLayers::bit(1), CollisionLayers::bit(0));
    const GHOST: CollisionLayers =
        CollisionLayers::new(CollisionLayers::bit(2), CollisionLayers::bit(2));

    #[test]
    fn default_is_none() {
        assert_eq!(CollisionLayers::default(), CollisionLayers::NONE);
        assert!(!CollisionLayers::NONE.interacts_with(&CollisionLayers::ALL));
        assert!(!CollisionLayers::ALL.interacts_with(&CollisionLayers::NONE));
    }

    #[test]
    fn all_interacts_with_all() {
        assert!(CollisionLayers::ALL.interacts_with(&CollisionLayers::ALL));
    }

    #[test]
    fn matching_pairs_interact() {
        assert!(PLAYER.interacts_with(&WALL));
        assert!(WALL.interacts_with(&PLAYER));
    }

    #[test]
    fn non_matching_pairs_do_not_interact() {
        assert!(!PLAYER.interacts_with(&GHOST));
        assert!(!GHOST.interacts_with(&WALL));
    }

    #[test]
    fn filtering_is_symmetric() {
        // `one_way` accepts `other`'s membership, but `other` does not accept
        // `one_way`'s membership. One side refusing is enough.
        let one_way = CollisionLayers::new(CollisionLayers::bit(0), CollisionLayers::bit(1));
        let other = CollisionLayers::new(CollisionLayers::bit(3), CollisionLayers::bit(0));

        assert!(other.accepts(&one_way));
        assert!(!one_way.accepts(&other));
        assert!(!one_way.interacts_with(&other));
    }

    #[test]
    fn sensors_belong_but_do_not_collide() {
        let sensor = CollisionLayers::sensor(CollisionLayers::bit(0));
        assert_eq!(sensor.memberships(), 1);
        assert_eq!(sensor.filters(), 0);
        assert!(!sensor.interacts_with(&PLAYER));
    }

    #[test]
    fn bit_index_is_bounded() {
        assert_eq!(CollisionLayers::bit(0), 1);
        assert_eq!(CollisionLayers::bit(31), 1 << 31);
        assert_eq!(CollisionLayers::bit(32), 0);
    }

    #[test]
    fn builders_keep_the_other_mask() {
        let layers = CollisionLayers::NONE
            .with_memberships(0b101)
            .with_filters(0b010);
        assert_eq!(layers.memberships(), 0b101);
        assert_eq!(layers.filters(), 0b010);
    }
}
