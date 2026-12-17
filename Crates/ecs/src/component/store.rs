/// Sparse-set storage for one component type across all entities.
///
/// `sparse` maps entity indices to positions in the dense `components`/`dense`
/// arrays, giving O(1) lookup, insertion, and swap-remove removal.
#[derive(Clone, Debug)]
pub struct ComponentStore<T> {
    /// [Entity ID] -> [Component Index]
    /// Maps Entity ID to Component index in a sparse set.
    /// Used for accessing a Component of a given Entity identified by an ID.
    pub sparse: Vec<Option<usize>>,
    /// Component index -> entity ID.
    /// Maps component indices back to entity IDs in a dense set.
    /// Used for detaching/removing components to have a "reverse lookup" available.
    pub dense: Vec<usize>,
    /// Component index -> component.
    /// Stores the actual components in a dense set.
    pub components: Vec<T>,
}

impl<T> ComponentStore<T> {
    /// Creates an empty component store.
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            components: Vec::new(),
        }
    }

    /// Attaches `component` to `entity_id`, replacing any value the entity
    /// already had for this component type.
    ///
    /// Re-attaching does not grow the store: the existing slot is overwritten
    /// in place, so `dense`/`components` never accumulate orphaned entries.
    pub fn attach(&mut self, entity_id: usize, component: T) {
        if entity_id >= self.sparse.len() {
            self.sparse.resize(entity_id + 1, None);
        }

        if let Some(component_index) = self.sparse[entity_id] {
            // Entity already has this component: overwrite in place so the
            // dense sets stay free of orphans.
            self.components[component_index] = component;
            return;
        }

        // Aquire next index
        let next_index = self.components.len();

        // Push to dense arrays
        self.components.push(component);
        self.dense.push(entity_id);

        // Update sparse map
        self.sparse[entity_id] = Some(next_index);
    }

    /// Removes and returns the component held by `entity_id`, if any.
    ///
    /// The dense arrays are swap-removed, updating the moved entity's sparse
    /// entry.
    pub fn detach(&mut self, entity_id: usize) -> Option<T> {
        if entity_id >= self.sparse.len() {
            // Cannot logically be present
            return None;
        }

        // Retrieve component access, return None if it doesn't exist
        let component_index = self.sparse[entity_id]?;

        // Clear sparse index
        self.sparse[entity_id] = None;

        // Swap remove on both dense arrays
        let component = self.components.swap_remove(component_index);
        self.dense.swap_remove(component_index);

        if component_index < self.components.len() {
            let moved_entity = self.dense[component_index];

            self.sparse[moved_entity] = Some(component_index);
        }

        Some(component)
    }

    /// Borrows the component held by `entity_id`, if any.
    pub fn get_component(&self, entity_id: usize) -> Option<&T> {
        if entity_id >= self.sparse.len() {
            // Cannot logically be present
            return None;
        }

        let component_index = self.sparse[entity_id]?;
        self.components.get(component_index)
    }

    /// Mutable access to the value `entity_id` holds.
    pub fn get_component_mut(&mut self, entity_id: usize) -> Option<&mut T> {
        if entity_id >= self.sparse.len() {
            // Cannot logically be present
            return None;
        }

        let component_index = self.sparse[entity_id]?;
        self.components.get_mut(component_index)
    }
}

impl<T> Default for ComponentStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::ComponentStore;

    #[test]
    fn component_values_correct() {
        let mut store = ComponentStore::<usize>::new();

        store.attach(0, 123);
        store.attach(100, 321);
        store.attach(500, 333);

        assert_eq!(store.get_component(0), Some(&123));
        assert_eq!(store.get_component(100), Some(&321));
        assert_eq!(store.get_component(500), Some(&333));
    }

    #[test]
    fn component_invalid_entity() {
        let mut store = ComponentStore::<usize>::new();

        store.attach(0, 123);
        store.attach(100, 321);
        store.attach(500, 333);

        assert_eq!(store.get_component(1), None);
        assert_eq!(store.get_component(99), None);
        assert_eq!(store.get_component(501), None);
    }

    #[test]
    fn component_gone_after_removing() {
        let mut store = ComponentStore::<usize>::new();

        store.attach(0, 123);
        store.attach(100, 321);
        store.attach(500, 333);

        store.detach(100);

        assert_eq!(store.get_component(100), None);
    }
}
