/// A generational handle identifying an entity in a [`World`](crate::World).
///
/// The `index` selects a slot in the world and the `generation` rejects stale
/// handles after the slot has been despawned and reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Entity {
    /// Slot index in the world's entity table.
    pub index: usize,
    /// Generation counter that distinguishes reused indices.
    pub generation: usize,
}

impl Entity {
    /// Creates an entity handle from a slot index and generation counter.
    pub fn new(index: usize, generation: usize) -> Self {
        Self { index, generation }
    }
}
