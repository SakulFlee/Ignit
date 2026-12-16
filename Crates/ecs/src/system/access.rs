use std::any::TypeId;
use std::collections::HashSet;

/// Declares the component and resource types a system reads and writes.
///
/// [`Schedule`](crate::Schedule) uses this to batch non-conflicting systems
/// for parallel execution.
#[derive(Debug, Clone, Default)]
pub struct ComponentAccess {
    /// Types read by the system.
    pub reads: HashSet<TypeId>,
    /// Types written by the system.
    pub writes: HashSet<TypeId>,
}

impl ComponentAccess {
    /// Creates an empty access declaration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a read of type `T` to this declaration.
    pub fn reads<T: 'static>(mut self) -> Self {
        self.reads.insert(TypeId::of::<T>());
        self
    }

    /// Adds a write of type `T` to this declaration.
    pub fn writes<T: 'static>(mut self) -> Self {
        self.writes.insert(TypeId::of::<T>());
        self
    }

    /// Whether this access set conflicts with `other`, i.e. either writes a
    /// type the other reads or writes.
    pub fn conflicts_with(&self, other: &ComponentAccess) -> bool {
        for ty in &self.writes {
            if other.writes.contains(ty) || other.reads.contains(ty) {
                return true;
            }
        }
        for ty in &self.reads {
            if other.writes.contains(ty) {
                return true;
            }
        }
        false
    }
}
