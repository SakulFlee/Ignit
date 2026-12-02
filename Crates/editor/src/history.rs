//! Snapshot history shared by every editor document.

use std::any::Any;
use std::sync::Arc;

use crate::document::EditorDocument;

/// A type-erased, cheaply cloneable document snapshot.
///
/// Documents choose their own snapshot type. The shell only stores and hands
/// them back through [`EditorDocument::restore`].
#[derive(Clone)]
pub struct Snapshot(Arc<dyn Any + Send + Sync>);

impl Snapshot {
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
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub label: String,
    pub before: Snapshot,
    pub after: Snapshot,
}

impl UndoEntry {
    pub fn new(label: impl Into<String>, before: Snapshot, after: Snapshot) -> Self {
        Self {
            label: label.into(),
            before,
            after,
        }
    }
}

/// Per-document undo/redo stack.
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
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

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

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|entry| entry.label.as_str())
    }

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
