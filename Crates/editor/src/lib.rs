//! # Ignit editor shell
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/editor/>
//!
//!
//! `ignit_editor` is the shared, headless editor infrastructure behind Ignit's
//! document editors. It deliberately knows nothing about Ignit's UI authoring
//! model, the 3D scene format, or rendering: document-specific editors
//! implement [`EditorDocument`] and plug into [`EditorShell`]. The shell never
//! inspects document data, so UI documents, scene documents, and future
//! document kinds share the same panels, history, selection model, and
//! property inspector.
//!
//! Rendering panels is the job of the editor application or a document-specific
//! editor crate. `ignit_editor` never depends on `ignit_ui`, `ignit_renderer`,
//! or any scene type.
//!
//! ## The headless editor shell
//!
//! [`EditorShell`] owns the live editor state:
//!
//! - a document registry and the active-document selection,
//! - per-document snapshot-based undo/redo with labelled commands,
//! - a panel registry that describes panels without building widgets,
//! - a project layout (documents, dock layout, preview surface),
//! - the generic outliner, selection, and property model,
//! - diagnostics contributed by the active document and the shell.
//!
//! ## The [`EditorDocument`] contract
//!
//! Every editable document implements [`EditorDocument`]. The trait exposes
//! downcast hooks for document-specific UI, a stable [`kind`](EditorDocument::kind),
//! a display title, full-state [`snapshot`](EditorDocument::snapshot) and
//! [`restore`](EditorDocument::restore) operations, a monotonic
//! [`state_revision`](EditorDocument::state_revision) used to skip no-op undo
//! entries, dirty tracking, on-disk saving, an outliner tree, selection,
//! property descriptors, and optional structural commands and diagnostics.
//!
//! ## Document registry and snapshot undo/redo
//!
//! The shell keeps documents keyed by [`DocumentId`] and tracks the open order
//! for tabs. Opening a document activates it; closing the active document falls
//! back to the most recently opened remaining document. Each document has its
//! own [`UndoStack`] of [`UndoEntry`] values. A history entry stores a
//! type-erased [`Snapshot`] before and after a mutation, a command label, and is
//! produced when the shell's [`begin_edit`](EditorShell::begin_edit) and
//! [`commit_edit`](EditorShell::commit_edit) brackets observe a changed
//! [`state_revision`](EditorDocument::state_revision). No-op revisions do not
//! create history entries.
//!
//! ## Selection and properties
//!
//! [`Selection`] holds stable document-item IDs plus a primary ID shown in the
//! inspector. Documents describe their hierarchy with [`OutlinerItem`] rows and
//! expose editable rows as [`PropertyDescriptor`] values carrying a
//! renderer-agnostic [`PropertyValue`] and an editor hint in [`PropertyKind`].
//! Selection changes are not undoable; property and structural changes made
//! through the shell are.
//!
//! ## Panel registry
//!
//! [`PanelRegistry`] stores [`PanelDescriptor`] metadata (ID, title, default
//! [`PanelRegion`], ordering, visibility, and optional owner kind) without
//! creating widgets. The editor application converts the descriptors into a
//! dock layout.
//!
//! ## Preview surface
//!
//! [`PreviewSurface`] records the preview canvas state: the selected
//! [`DevicePreset`], zoom factor, and pan offset. It is pure state with no GPU
//! dependency; the application reads it when sizing and rendering the preview.
//!
//! ## Project layout
//!
//! [`EditorProject`] is the serializable project description: name, root
//! directory, registered documents, open document IDs, and optional serialized
//! dock layout, theme name, and editor chrome state. It loads and saves through
//! `ignit_serialization` document formats, resolves relative paths against the
//! project root, and writes files through [`atomic_write`].
//!
//! ## Example
//!
//! ```
//! use ignit_editor::{
//!     DocumentId, EditorProject, PanelDescriptor, PanelRegion, PanelRegistry, Selection,
//! };
//!
//! let id = DocumentId::next();
//! assert!(id.to_string().starts_with("document-"));
//!
//! let selection = Selection::single("node");
//! assert_eq!(selection.primary(), Some("node"));
//!
//! let mut panels = PanelRegistry::new();
//! panels.register(PanelDescriptor::new(
//!     "outliner",
//!     "Outliner",
//!     PanelRegion::Left,
//! ));
//! assert!(panels.contains("outliner"));
//!
//! let project = EditorProject::new("Demo", "Examples/demo");
//! assert!(project.resolve("Assets/hud.ui.ron").ends_with("Assets/hud.ui.ron"));
//! ```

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
