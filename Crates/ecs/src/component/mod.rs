mod store;
pub use store::*;

mod world_store;
pub use world_store::*;

use std::{any::Any, fmt::Debug};

/// Any `Debug + Send + Sync` value that can be stored on an entity.
///
/// The trait is blanket-implemented for every type satisfying those bounds,
/// so gameplay types do not need to derive or implement anything extra.
pub trait Component: Any + Debug + Send + Sync {
    /// Creates an empty component store for `Self`.
    fn make_store(&self) -> ComponentStore<Self>
    where
        Self: Sized,
    {
        ComponentStore::new()
    }
}

impl<T: Any + Debug + Send + Sync> Component for T {}

#[cfg(test)]
mod tests {
    use std::any::{Any, TypeId};

    use crate::{Component, ComponentStore};

    #[derive(Debug)]
    struct TestComponent;

    #[test]
    fn store_creation() {
        let test_component = TestComponent;
        let store = test_component.make_store();
        assert_eq!(
            TypeId::of::<ComponentStore<TestComponent>>(),
            store.type_id()
        );
    }
}
