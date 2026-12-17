//! Entity-to-handle registration.
//!
//! Backends identify bodies and colliders with compact handles, while the
//! engine identifies objects with generational entities. [`HandleRegistry`]
//! owns that mapping in both directions.
//!
//! Handles are **never reused**: the counter only moves forward. A handle from
//! a despawned entity therefore cannot silently alias a new one, and lookups of
//! stale handles simply return [`None`](Option).

use std::hash::Hash;

use hashbrown::HashMap;

/// A stable handle for a physics object, independent of 2D or 3D.
///
/// The value is opaque: backends use it as their slot key, and gameplay code
/// only passes it around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PhysicsHandle(u32);

impl PhysicsHandle {
    /// A handle that is never assigned to a live object.
    pub const INVALID: Self = Self(u32::MAX);

    /// Wraps a raw slot id.
    ///
    /// Only backends that own the slot space should construct handles by hand;
    /// everything else receives them from the world.
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// The raw slot id.
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Whether this is the reserved invalid handle.
    pub const fn is_invalid(self) -> bool {
        self.0 == u32::MAX
    }
}

impl std::fmt::Display for PhysicsHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_invalid() {
            write!(formatter, "PhysicsHandle(invalid)")
        } else {
            write!(formatter, "PhysicsHandle({})", self.0)
        }
    }
}

/// A bidirectional map between caller identities (usually entities) and
/// physics handles.
///
/// `E` is the caller's identity type; it may be an entity or a plain id. The
/// caller decides what counts as "still alive" via [`retain`](Self::retain).
#[derive(Debug, Clone)]
pub struct HandleRegistry<E: Copy + Eq + Hash> {
    next: u32,
    to_handle: HashMap<E, PhysicsHandle>,
    to_element: HashMap<PhysicsHandle, E>,
}

impl<E: Copy + Eq + Hash> Default for HandleRegistry<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E: Copy + Eq + Hash> HandleRegistry<E> {
    /// Creates an empty registry with no elements or handles.
    pub fn new() -> Self {
        Self {
            next: 0,
            to_handle: HashMap::new(),
            to_element: HashMap::new(),
        }
    }

    /// Returns the existing handle for `element`, or registers a new one.
    ///
    /// Registering the same element twice is a no-op, so callers can call this
    /// every frame without churn.
    pub fn insert(&mut self, element: E) -> PhysicsHandle {
        if let Some(handle) = self.to_handle.get(&element) {
            return *handle;
        }

        let handle = PhysicsHandle(self.next);
        self.next += 1;
        self.to_handle.insert(element, handle);
        self.to_element.insert(handle, element);
        handle
    }

    /// The handle for `element`, if registered.
    pub fn handle(&self, element: &E) -> Option<PhysicsHandle> {
        self.to_handle.get(element).copied()
    }

    /// The element for `handle`, if still registered.
    pub fn element(&self, handle: PhysicsHandle) -> Option<E> {
        self.to_element.get(&handle).copied()
    }

    /// Removes `element` and returns its handle.
    pub fn remove(&mut self, element: &E) -> Option<PhysicsHandle> {
        let handle = self.to_handle.remove(element)?;
        self.to_element.remove(&handle);
        Some(handle)
    }

    /// Removes `handle` and returns its element.
    pub fn remove_handle(&mut self, handle: PhysicsHandle) -> Option<E> {
        let element = self.to_element.remove(&handle)?;
        self.to_handle.remove(&element);
        Some(element)
    }

    /// Drops every element for which `keep` returns `false`.
    ///
    /// Returns the removed elements so callers can release backend resources.
    pub fn retain(&mut self, mut keep: impl FnMut(&E) -> bool) -> Vec<E> {
        let stale: Vec<E> = self
            .to_handle
            .keys()
            .copied()
            .filter(|element| !keep(element))
            .collect();

        for element in &stale {
            self.remove(element);
        }

        stale
    }

    /// Drops every element for which `keep` returns `false`, returning their
    /// handles. Handy when the backend is keyed by handle.
    pub fn retain_handles(&mut self, mut keep: impl FnMut(&E) -> bool) -> Vec<PhysicsHandle> {
        let stale: Vec<E> = self
            .to_handle
            .keys()
            .copied()
            .filter(|element| !keep(element))
            .collect();

        stale
            .iter()
            .filter_map(|element| self.remove(element))
            .collect()
    }

    /// Whether `element` currently has a registered handle.
    pub fn contains(&self, element: &E) -> bool {
        self.to_handle.contains_key(element)
    }

    /// Number of registered elements.
    pub fn len(&self) -> usize {
        self.to_handle.len()
    }

    /// Whether the registry contains no elements.
    pub fn is_empty(&self) -> bool {
        self.to_handle.is_empty()
    }

    /// Iterates over `(element, handle)` pairs in unspecified order.
    pub fn iter(&self) -> impl Iterator<Item = (E, PhysicsHandle)> + '_ {
        self.to_handle
            .iter()
            .map(|(element, handle)| (*element, *handle))
    }

    /// Removes everything, e.g. on scene reload.
    pub fn clear(&mut self) {
        self.to_handle.clear();
        self.to_element.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_is_idempotent() {
        let mut registry = HandleRegistry::new();
        let first = registry.insert(7u32);
        let second = registry.insert(7u32);

        assert_eq!(first, second);
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn handles_round_trip_both_ways() {
        let mut registry = HandleRegistry::new();
        let handle = registry.insert(42u32);

        assert_eq!(registry.handle(&42u32), Some(handle));
        assert_eq!(registry.element(handle), Some(42u32));
        assert!(registry.contains(&42u32));
    }

    #[test]
    fn removal_clears_both_directions() {
        let mut registry = HandleRegistry::new();
        let handle = registry.insert(3u32);

        assert_eq!(registry.remove(&3u32), Some(handle));
        assert_eq!(registry.handle(&3u32), None);
        assert_eq!(registry.element(handle), None);
        assert!(registry.is_empty());
    }

    #[test]
    fn removing_by_handle_also_clears_the_forward_map() {
        let mut registry = HandleRegistry::new();
        let handle = registry.insert(9u32);

        assert_eq!(registry.remove_handle(handle), Some(9u32));
        assert!(!registry.contains(&9u32));
    }

    #[test]
    fn stale_handles_never_alias_new_objects() {
        let mut registry = HandleRegistry::new();
        let stale = registry.insert(1u32);
        registry.remove(&1u32);

        let fresh = registry.insert(2u32);
        assert_ne!(stale, fresh);
        assert_eq!(registry.element(stale), None);
    }

    #[test]
    fn retain_drops_dead_elements() {
        let mut registry = HandleRegistry::new();
        registry.insert(1u32);
        registry.insert(2u32);
        registry.insert(3u32);

        let removed = registry.retain(|element| *element != 2);
        assert_eq!(removed, vec![2]);

        assert!(registry.contains(&1u32));
        assert!(!registry.contains(&2u32));
        assert!(registry.contains(&3u32));
    }

    #[test]
    fn retain_handles_reports_the_released_handles() {
        let mut registry = HandleRegistry::new();
        let keep = registry.insert(1u32);
        let drop = registry.insert(2u32);

        let removed = registry.retain_handles(|element| *element == 1);
        assert_eq!(removed, vec![drop]);
        assert_eq!(registry.element(keep), Some(1u32));
    }

    #[test]
    fn removal_is_safe_to_repeat() {
        let mut registry = HandleRegistry::new();
        let handle = registry.insert(5u32);

        assert!(registry.remove(&5u32).is_some());
        assert!(registry.remove(&5u32).is_none());
        assert!(registry.remove_handle(handle).is_none());
    }

    #[test]
    fn clear_resets_lookups_but_not_the_counter() {
        let mut registry = HandleRegistry::new();
        let old = registry.insert(1u32);
        registry.clear();

        assert!(registry.is_empty());
        let new = registry.insert(1u32);
        assert_ne!(new, old);
    }

    #[test]
    fn invalid_handle_is_reserved() {
        assert!(PhysicsHandle::INVALID.is_invalid());
        assert!(!PhysicsHandle::from_raw(0).is_invalid());
        assert_eq!(
            format!("{}", PhysicsHandle::INVALID),
            "PhysicsHandle(invalid)"
        );
        assert_eq!(
            format!("{}", PhysicsHandle::from_raw(3)),
            "PhysicsHandle(3)"
        );
    }
}
