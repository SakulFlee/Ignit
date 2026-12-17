use crate::ComponentStore;

/// A cloned copy of a component store's dense and sparse arrays.
pub struct Snapshot<T> {
    /// Entity index to dense component index mapping.
    pub sparse: Vec<Option<usize>>,
    /// Dense set of entity indices.
    pub dense: Vec<usize>,
    /// Dense set of component values.
    pub components: Vec<T>,
}

impl<T: Clone> Snapshot<T> {
    /// Copies the store's sparse, dense, and component arrays.
    pub fn clone_from_store(store: &ComponentStore<T>) -> Self {
        Self {
            sparse: store.sparse.clone(),
            dense: store.dense.clone(),
            components: store.components.clone(),
        }
    }
}

impl<T: std::fmt::Debug + Send + Sync + 'static> Snapshot<T> {
    /// Replaces the world's store for `T` with this snapshot's arrays.
    pub fn merge_into(self, world: &crate::World) {
        let store = world
            .get_component_store_mut::<T>()
            .expect("ComponentStore disappeared during snapshot");
        let typed = store.get_mut_store();
        typed.sparse = self.sparse;
        typed.dense = self.dense;
        typed.components = self.components;
    }
}
