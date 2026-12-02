//! Document abstraction, selection, outliner, and generic property model.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::history::Snapshot;

/// Stable process-local document handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentId(pub u64);

impl DocumentId {
    pub fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for DocumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "document-{}", self.0)
    }
}

/// Selection of stable document-item IDs. The primary entry is the one shown
/// in the inspector.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    ids: Vec<String>,
    primary: Option<String>,
}

impl Selection {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn single(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            primary: Some(id.clone()),
            ids: vec![id],
        }
    }

    pub fn multiple(ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let ids: Vec<String> = ids.into_iter().map(Into::into).collect();
        let primary = ids.last().cloned();
        Self { ids, primary }
    }

    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn primary(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    pub fn primary_id(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.iter().any(|candidate| candidate == id)
    }

    pub fn set_primary(&mut self, id: Option<String>) {
        match id {
            Some(id) => {
                if !self.ids.contains(&id) {
                    self.ids.push(id.clone());
                }
                self.primary = Some(id);
            }
            None => {
                self.primary = self.ids.last().cloned();
            }
        }
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.primary = None;
    }

    /// Drops an item that no longer exists in the document.
    pub fn remove(&mut self, id: &str) {
        self.ids.retain(|candidate| candidate != id);
        if self.primary.as_deref() == Some(id) {
            self.primary = self.ids.last().cloned();
        }
    }
}

/// One row in the outliner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlinerItem {
    pub id: String,
    pub label: String,
    /// Zero-based nesting depth.
    pub depth: usize,
    pub has_children: bool,
    /// Whether this item is the last sibling under its parent.
    pub is_last: bool,
    /// For each ancestor, whether that ancestor is the last sibling at its level.
    ///
    /// The first entry is the root, which is rendered separately.
    pub ancestors_last: Vec<bool>,
}

impl OutlinerItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>, depth: usize) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            depth,
            has_children: false,
            is_last: true,
            ancestors_last: Vec::new(),
        }
    }
}

/// A generic, renderer-agnostic property value.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyValue {
    Text(String),
    Bool(bool),
    Number(f64),
    Integer(i64),
    Color([f32; 4]),
    Choice(String),
    Vector2([f32; 2]),
}

impl PropertyValue {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            Self::Choice(value) => Some(value),
            _ => None,
        }
    }

    pub fn bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Integer(value) => Some(*value as f64),
            _ => None,
        }
    }

    pub fn integer(&self) -> Option<i64> {
        match self {
            Self::Integer(value) => Some(*value),
            Self::Number(value) => Some(*value as i64),
            _ => None,
        }
    }

    pub fn color(&self) -> Option<[f32; 4]> {
        match self {
            Self::Color(value) => Some(*value),
            _ => None,
        }
    }

    pub fn vector2(&self) -> Option<[f32; 2]> {
        match self {
            Self::Vector2(value) => Some(*value),
            _ => None,
        }
    }
}

/// Editor representation for a property row.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyKind {
    Text,
    Bool,
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
    },
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    Color,
    Choice {
        options: Vec<String>,
    },
    Vector2,
}

impl PropertyKind {
    pub fn number() -> Self {
        Self::Number {
            min: None,
            max: None,
            step: 1.0,
        }
    }

    pub fn bounded_number(min: f64, max: f64, step: f64) -> Self {
        Self::Number {
            min: Some(min),
            max: Some(max),
            step,
        }
    }

    pub fn choice(options: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::Choice {
            options: options.into_iter().map(Into::into).collect(),
        }
    }
}

/// A property row offered by a document for the active selection.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyDescriptor {
    pub id: String,
    pub label: String,
    pub group: String,
    pub value: PropertyValue,
    pub kind: PropertyKind,
    pub enabled: bool,
}

impl PropertyDescriptor {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        group: impl Into<String>,
        value: PropertyValue,
        kind: PropertyKind,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group: group.into(),
            value,
            kind,
            enabled: true,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
}

impl Diagnostic {
    pub fn info(message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Info,
            message: message.into(),
        }
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Warning,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Error,
            message: message.into(),
        }
    }
}

/// Document-agnostic structural commands used by shell toolbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorCommand {
    /// Add a child to the selected item, or a root when nothing is selected.
    AddItem,
    AddSibling,
    RemoveSelection,
    MoveUp,
    MoveDown,
    /// Move the selection out one level (to the grandparent).
    ReparentOut,
    DuplicateSelection,
}

/// The contract every editable document implements.
///
/// The shell never inspects document data. It only calls this trait, so UI
/// documents and scene documents can share the same panels, undo stack, and
/// property inspector.
pub trait EditorDocument: Send + Sync {
    /// Downcast hook used by document-specific editor UI.
    fn as_any(&self) -> &dyn std::any::Any;

    /// Mutable downcast hook used by document-specific editor UI.
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;

    /// Stable kind used by project files, e.g. `"ui"` or `"scene"`.
    fn kind(&self) -> &'static str;

    fn title(&self) -> String;

    /// Captures the complete document state for undo/redo.
    fn snapshot(&self) -> Snapshot;

    /// Replaces the complete document state with a snapshot from
    /// [`snapshot`](Self::snapshot).
    fn restore(&mut self, snapshot: Snapshot) -> Result<(), String>;

    /// Monotonic revision, bumped by every document mutation. The shell uses
    /// this to skip no-op undo entries.
    fn state_revision(&self) -> u64;

    fn is_dirty(&self) -> bool;

    fn mark_saved(&mut self);

    /// Writes the document to `path` in its canonical on-disk format.
    fn save_to(&mut self, path: &str) -> Result<(), String>;

    fn outliner(&self) -> Vec<OutlinerItem>;

    fn selection(&self) -> Selection;

    fn set_selection(&mut self, selection: Selection);

    /// Properties for the current selection.
    fn properties(&self) -> Vec<PropertyDescriptor>;

    fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String>;

    /// Applies a structural command. Documents without structure leave the
    /// default unsupported result.
    fn command(&mut self, _command: EditorCommand) -> Result<(), String> {
        Err("this document does not support structural commands".to_string())
    }

    /// Validation or parser diagnostics for the editor's diagnostics panel.
    fn diagnostics(&self) -> Vec<Diagnostic> {
        Vec::new()
    }
}
