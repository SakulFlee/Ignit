//! Snapshot history shared by every editor document.

use std::any::Any;
use std::sync::Arc;

use crate::document::EditorDocument;

/// A type-erased, cheaply cloneable document snapshot.
///
/// Documents choose their own snapshot type. The shell only stores and hands
/// them back through [`EditorDocument::restore`]. Cloning a snapshot is cheap
/// because the stored value is shared behind an [`Arc`].
///
/// # Example
///
/// ```
/// use ignit_editor::Snapshot;
///
/// let snapshot = Snapshot::new(vec![1_u8, 2, 3]);
/// assert!(snapshot.is::<Vec<u8>>());
/// assert_eq!(snapshot.get::<Vec<u8>>(), Some(vec![1, 2, 3]));
/// assert!(snapshot.get::<String>().is_none());
/// ```
#[derive(Clone)]
pub struct Snapshot(Arc<dyn Any + Send + Sync>);

impl Snapshot {
    /// Wraps a cloneable document state value in a snapshot.
    pub fn new<T: Any + Send + Sync>(value: T) -> Self {
        Self(Arc::new(value))
    }

    /// Clones the stored value when it has the requested type.
    pub fn get<T: Any + Send + Sync + Clone>(&self) -> Option<T> {
        self.0
            .clone()
            .downcast::<T>()
            .ok()
            .map(|value| (*value).clone())
    }

    /// Returns `true` when the stored value has the requested type.
    pub fn is<T: Any>(&self) -> bool {
        self.0.is::<T>()
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Snapshot(..)")
    }
}

/// One reversible command: the state before and after it.
///
/// Labels describe the user-facing action and are surfaced by undo/redo menu
/// entries.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    /// User-facing command label, such as `"Set opacity"`.
    pub label: String,
    /// Document state captured before the command ran.
    pub before: Snapshot,
    /// Document state captured after the command ran.
    pub after: Snapshot,
}

impl UndoEntry {
    /// Creates an undo entry from a label and the before/after snapshots.
    pub fn new(label: impl Into<String>, before: Snapshot, after: Snapshot) -> Self {
        Self {
            label: label.into(),
            before,
            after,
        }
    }
}

/// Per-document undo/redo stack.
///
/// The stack stores completed [`UndoEntry`] values up to a fixed `limit`,
/// dropping the oldest entries when the limit is exceeded. Recording a new
/// command clears the redo branch.
///
/// # Example
///
/// ```
/// use ignit_editor::{Snapshot, UndoEntry, UndoStack};
///
/// let mut stack = UndoStack::new(4);
/// stack.record(UndoEntry::new(
///     "move",
///     Snapshot::new(0_u32),
///     Snapshot::new(1_u32),
/// ));
/// assert!(stack.can_undo());
/// assert!(!stack.can_redo());
/// assert_eq!(stack.undo_label(), Some("move"));
/// assert_eq!(stack.undo_len(), 1);
///
/// stack.clear();
/// assert!(!stack.can_undo());
/// ```
#[derive(Clone, Debug)]
pub struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    limit: usize,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(128)
    }
}

impl UndoStack {
    /// Creates an empty stack that retains at most `limit` undo entries.
    ///
    /// A limit of zero is treated as one.
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Returns the maximum number of retained undo entries.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Records a completed command and clears the redo branch.
    pub fn record(&mut self, entry: UndoEntry) {
        self.undo.push(entry);
        if self.undo.len() > self.limit {
            let excess = self.undo.len() - self.limit;
            self.undo.drain(0..excess);
        }
        self.redo.clear();
    }

    /// Returns `true` when there is an entry available to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns `true` when there is an entry available to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Returns the number of entries on the undo side.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Returns the number of entries on the redo side.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Returns the label of the next command that would be undone.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|entry| entry.label.as_str())
    }

    /// Returns the label of the next command that would be redone.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|entry| entry.label.as_str())
    }

    /// Restores the previous state. Returns the command label when it applied.
    pub fn undo(&mut self, document: &mut dyn EditorDocument) -> Result<Option<String>, String> {
        let Some(entry) = self.undo.pop() else {
            return Ok(None);
        };
        document.restore(entry.before.clone())?;
        let label = entry.label.clone();
        self.redo.push(entry);
        Ok(Some(label))
    }

    /// Reapplies the next state. Returns the command label when it applied.
    pub fn redo(&mut self, document: &mut dyn EditorDocument) -> Result<Option<String>, String> {
        let Some(entry) = self.redo.pop() else {
            return Ok(None);
        };
        document.restore(entry.after.clone())?;
        let label = entry.label.clone();
        self.undo.push(entry);
        Ok(Some(label))
    }

    /// Clears both the undo and redo stacks.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_clone_the_stored_value() {
        let snapshot = Snapshot::new(vec![1_u32, 2, 3]);
        assert_eq!(snapshot.get::<Vec<u32>>(), Some(vec![1, 2, 3]));
        assert!(snapshot.is::<Vec<u32>>());
        assert!(snapshot.get::<String>().is_none());
    }

    #[test]
    fn stack_respects_its_limit() {
        let mut stack = UndoStack::new(2);
        for index in 0..4 {
            stack.record(UndoEntry::new(
                format!("cmd-{index}"),
                Snapshot::new(index),
                Snapshot::new(index + 1),
            ));
        }
        assert_eq!(stack.undo_len(), 2);
        assert_eq!(stack.undo_label(), Some("cmd-3"));
    }
}
