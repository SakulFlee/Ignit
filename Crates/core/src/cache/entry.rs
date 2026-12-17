use std::{ops::Deref, sync::Arc, time::Instant};

/// A cache value with an optional timestamp marking when its last external
/// reference was released.
#[derive(Debug)]
pub struct CacheEntry<Value> {
    inner: Arc<Value>,
    unused_since: Option<Instant>,
}

impl<Value> CacheEntry<Value> {
    /// Wraps `value` in a new cache entry with no unused timestamp.
    pub fn new(value: Value) -> Self {
        Self {
            inner: Arc::new(value),
            unused_since: None,
        }
    }

    /// Updates `unused_since` from the strong reference count: records the
    /// current time when this entry is the only owner, or clears it while
    /// other owners still hold the value.
    pub fn cleanup_check(&mut self) {
        if Arc::<Value>::strong_count(&self.inner) == 1 {
            self.unused_since = Some(Instant::now());
        } else {
            self.unused_since = None;
        }
    }

    /// Borrows the cached value.
    pub fn inner(&self) -> &Value {
        &self.inner
    }

    /// Clones the shared handle to the cached value, keeping the entry alive.
    pub fn clone_inner(&self) -> Arc<Value> {
        self.inner.clone()
    }

    /// The moment the last external reference was dropped, if currently unused.
    pub fn unused_since(&self) -> Option<&Instant> {
        self.unused_since.as_ref()
    }
}

impl<Value> Deref for CacheEntry<Value> {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
