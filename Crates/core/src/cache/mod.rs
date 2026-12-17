use std::{
    hash::Hash,
    ops::{Deref, DerefMut},
    time::Duration,
};

use hashbrown::HashMap;
use log::debug;

mod entry;
pub use entry::*;

/// A map of cached values that drops entries once their last external handle
/// has been unused for longer than the configured timeout.
///
/// Values are stored as [`CacheEntry`] handles; clone an entry's inner `Arc`
/// to keep it alive. [`cleanup`](Self::cleanup) marks currently unreferenced
/// entries and evicts them after the timeout.
///
/// ```
/// use std::time::Duration;
/// use ignit_core::cache::{Cache, CacheEntry};
///
/// let mut cache = Cache::new(Duration::ZERO);
/// cache.insert("answer", CacheEntry::new(42));
///
/// // A live external handle keeps the entry alive across cleanup.
/// let held = cache.get("answer").unwrap().clone_inner();
/// cache.cleanup();
/// assert!(cache.contains_key("answer"));
///
/// // Once the last handle is dropped, the next cleanup evicts it.
/// drop(held);
/// std::thread::sleep(Duration::from_millis(1));
/// cache.cleanup();
/// assert!(!cache.contains_key("answer"));
/// ```
#[derive(Debug)]
pub struct Cache<Key, Value>
where
    Key: Sized + Hash + PartialEq + Eq + Clone,
    Value: Sized,
{
    timeout: Duration,
    map: HashMap<Key, CacheEntry<Value>>,
}

impl<Key, Value> Default for Cache<Key, Value>
where
    Key: Sized + Hash + PartialEq + Eq + Clone,
    Value: Sized,
{
    fn default() -> Self {
        Self::new(Duration::from_secs(5))
    }
}

impl<Key, Value> Cache<Key, Value>
where
    Key: Sized + Hash + PartialEq + Eq + Clone,
    Value: Sized,
{
    /// Creates an empty cache with the given unused-entry timeout.
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            map: HashMap::new(),
        }
    }

    /// Refreshes unused-entry timestamps and evicts entries whose external
    /// handles have been gone longer than the timeout.
    pub fn cleanup(&mut self) {
        self.map.values_mut().for_each(CacheEntry::cleanup_check);

        #[cfg(debug_assertions)]
        let before = self.map.len();

        self.map
            .retain(|_, v| v.unused_since().is_none_or(|x| x.elapsed() <= self.timeout));

        #[cfg(debug_assertions)]
        {
            let after = self.map.len();
            debug!("Cache cleanup: {before} -> {after} entries (before -> after)");
        }
    }
}

impl<Key, Value> Deref for Cache<Key, Value>
where
    Key: Sized + Hash + PartialEq + Eq + Clone,
    Value: Sized,
{
    type Target = HashMap<Key, CacheEntry<Value>>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl<Key, Value> DerefMut for Cache<Key, Value>
where
    Key: Sized + Hash + PartialEq + Eq + Clone,
    Value: Sized,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}
