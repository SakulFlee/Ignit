//! # Ignit editor shell
//!
//! Shared, headless editor infrastructure. This crate deliberately knows
//! nothing about Ignit's UI authoring model or the 3D scene format: editors
//! implement [`EditorDocument`] and plug into [`EditorShell`].
//!
//! The shell owns:
//!
//! - a document registry and the active-document selection,
//! - snapshot-based undo/redo with labelled commands,
//! - a panel registry that describes panels without building widgets,
//! - a project layout (documents, dock layout, preview surface),
//! - the generic outliner/selection/property model.
//!
//! Rendering panels is the job of the editor application or a document-specific
//! editor crate. `ignit_editor` never depends on `ignit_ui`, `ignit_renderer`,
//! or any scene type.

pub mod document;
pub mod history;
pub mod panel;
pub mod preview;
pub mod project;
pub mod shell;

pub use document::{
    Diagnostic, DiagnosticSeverity, DocumentId, EditorCommand, EditorDocument, OutlinerItem,
    PropertyDescriptor, PropertyKind, PropertyValue, Selection,
};
pub use history::{Snapshot, UndoEntry, UndoStack};
pub use panel::{PanelDescriptor, PanelId, PanelRegion, PanelRegistry};
pub use preview::{DevicePreset, PreviewSurface};
pub use project::{EditorProject, EditorProjectDocument, atomic_write};
pub use shell::{DocumentInfo, EditorShell};
