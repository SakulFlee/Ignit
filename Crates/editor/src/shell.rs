//! The shared editor shell: documents, undo/redo, panels, and project state.

use std::collections::BTreeMap;

use crate::document::{
    Diagnostic, DocumentId, EditorDocument, OutlinerItem, PropertyDescriptor, PropertyValue,
    Selection,
};
use crate::history::{Snapshot, UndoEntry, UndoStack};
use crate::panel::{PanelDescriptor, PanelRegistry};
use crate::preview::{DevicePreset, PreviewSurface};
use crate::project::{EditorProject, EditorProjectDocument};

struct DocumentEntry {
    id: DocumentId,
    path: Option<String>,
    document: Box<dyn EditorDocument>,
}

struct PendingEdit {
    document: DocumentId,
    revision: u64,
    before: Snapshot,
}

/// Public, cheap document metadata for tabs and the outliner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentInfo {
    /// Stable ID assigned by the shell.
    pub id: DocumentId,
    /// Current display title from the document.
    pub title: String,
    /// Document kind reported by the document.
    pub kind: String,
    /// On-disk path, when the document has one.
    pub path: Option<String>,
    /// Whether the document has unsaved changes.
    pub dirty: bool,
}

/// The editor shell.
///
/// The shell owns open documents, their per-document undo stacks, the active
/// document selection, panel metadata, the preview surface state, diagnostics,
/// and the current [`EditorProject`]. It is fully headless and can be driven
/// from any UI layer.
///
/// # Example
///
/// ```
/// use ignit_editor::{
///     EditorDocument, EditorShell, OutlinerItem, PropertyDescriptor, PropertyKind,
///     PropertyValue, Selection, Snapshot,
/// };
///
/// #[derive(Clone, PartialEq)]
/// struct Note {
///     text: String,
///     revision: u64,
///     selection: Selection,
/// }
///
/// impl EditorDocument for Note {
///     fn as_any(&self) -> &dyn std::any::Any {
///         self
///     }
///
///     fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
///         self
///     }
///
///     fn kind(&self) -> &'static str {
///         "note"
///     }
///
///     fn title(&self) -> String {
///         self.text.clone()
///     }
///
///     fn snapshot(&self) -> Snapshot {
///         Snapshot::new(self.clone())
///     }
///
///     fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
///         *self = snapshot.get::<Self>().ok_or("bad snapshot")?;
///         Ok(())
///     }
///
///     fn state_revision(&self) -> u64 {
///         self.revision
///     }
///
///     fn is_dirty(&self) -> bool {
///         false
///     }
///
///     fn mark_saved(&mut self) {}
///
///     fn save_to(&mut self, _path: &str) -> Result<(), String> {
///         Ok(())
///     }
///
///     fn outliner(&self) -> Vec<OutlinerItem> {
///         Vec::new()
///     }
///
///     fn selection(&self) -> Selection {
///         self.selection.clone()
///     }
///
///     fn set_selection(&mut self, selection: Selection) {
///         self.selection = selection;
///     }
///
///     fn properties(&self) -> Vec<PropertyDescriptor> {
///         vec![PropertyDescriptor::new(
///             "text",
///             "Text",
///             "General",
///             PropertyValue::Text(self.text.clone()),
///             PropertyKind::Text,
///         )]
///     }
///
///     fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
///         if id != "text" {
///             return Err(format!("unknown property {id}"));
///         }
///         self.text = value.text().unwrap_or_default().to_string();
///         self.revision += 1;
///         Ok(())
///     }
/// }
///
/// let mut shell = EditorShell::new();
/// shell.open_document(
///     Box::new(Note {
///         text: "first".into(),
///         revision: 0,
///         selection: Selection::none(),
///     }),
///     None,
/// );
/// shell
///     .set_property("text", PropertyValue::Text("second".into()))
///     .unwrap();
/// assert!(shell.can_undo());
/// assert_eq!(shell.undo().unwrap().as_deref(), Some("Set text"));
/// assert_eq!(shell.active_document().unwrap().title(), "first");
/// ```
pub struct EditorShell {
    documents: BTreeMap<DocumentId, DocumentEntry>,
    order: Vec<DocumentId>,
    active: Option<DocumentId>,
    history: BTreeMap<DocumentId, UndoStack>,
    pending: Option<PendingEdit>,
    panels: PanelRegistry,
    project: EditorProject,
    preview: PreviewSurface,
    diagnostics: Vec<Diagnostic>,
}

impl Default for EditorShell {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorShell {
    /// Creates an empty shell with no documents, panels, or project configured.
    pub fn new() -> Self {
        Self {
            documents: BTreeMap::new(),
            order: Vec::new(),
            active: None,
            history: BTreeMap::new(),
            pending: None,
            panels: PanelRegistry::new(),
            project: EditorProject::default(),
            preview: PreviewSurface::default(),
            diagnostics: Vec::new(),
        }
    }

    // -- documents ---------------------------------------------------------

    /// Adds a document and makes it active.
    ///
    /// The document receives a fresh [`DocumentId`] allocated by
    /// [`DocumentId::next`].
    pub fn open_document(
        &mut self,
        document: Box<dyn EditorDocument>,
        path: Option<String>,
    ) -> DocumentId {
        self.open_document_with_id(DocumentId::next(), document, path)
    }

    /// Registers a document under an existing ID, ensures it has a history
    /// stack, and makes it active.
    ///
    /// The ID is appended to the tab order if not already present. Registering
    /// an ID that is already open replaces the stored document entry in place
    /// and preserves its existing history stack.
    pub fn open_document_with_id(
        &mut self,
        id: DocumentId,
        document: Box<dyn EditorDocument>,
        path: Option<String>,
    ) -> DocumentId {
        self.documents
            .insert(id, DocumentEntry { id, path, document });
        if !self.order.contains(&id) {
            self.order.push(id);
        }
        self.history.entry(id).or_default();
        self.active = Some(id);
        id
    }

    /// Closes a document and removes its history.
    ///
    /// Returns `false` when `id` is not open. Closing the active document
    /// activates the most recently opened remaining document, if any. Any
    /// pending edit belonging to the closed document is discarded.
    pub fn close_document(&mut self, id: DocumentId) -> bool {
        if self.documents.remove(&id).is_none() {
            return false;
        }
        self.order.retain(|candidate| *candidate != id);
        self.history.remove(&id);
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.document == id)
        {
            self.pending = None;
        }
        if self.active == Some(id) {
            self.active = self.order.last().copied();
        }
        true
    }

    /// Commits any pending edit and activates the given document.
    ///
    /// Returns `false` without changing the active document when `id` is not
    /// open.
    pub fn activate(&mut self, id: DocumentId) -> bool {
        if !self.documents.contains_key(&id) {
            return false;
        }
        self.commit_edit("Edit");
        self.active = Some(id);
        true
    }

    /// Returns the ID of the active document, if one is open.
    pub fn active_id(&self) -> Option<DocumentId> {
        self.active
    }

    /// Returns a shared reference to the active document, if one is open.
    pub fn active_document(&self) -> Option<&(dyn EditorDocument + '_)> {
        self.active
            .and_then(|id| self.documents.get(&id))
            .map(|entry| entry.document.as_ref())
    }

    /// Returns a mutable reference to the active document, if one is open.
    pub fn active_document_mut(&mut self) -> Option<&mut (dyn EditorDocument + '_)> {
        let id = self.active?;
        match self.documents.get_mut(&id) {
            Some(entry) => Some(&mut *entry.document),
            None => None,
        }
    }

    /// Returns a shared reference to the document with the given ID.
    pub fn document(&self, id: DocumentId) -> Option<&(dyn EditorDocument + '_)> {
        self.documents.get(&id).map(|entry| entry.document.as_ref())
    }

    /// Returns a mutable reference to the document with the given ID.
    pub fn document_mut(&mut self, id: DocumentId) -> Option<&mut (dyn EditorDocument + '_)> {
        match self.documents.get_mut(&id) {
            Some(entry) => Some(&mut *entry.document),
            None => None,
        }
    }

    /// Returns metadata for every open document in tab order.
    pub fn documents(&self) -> Vec<DocumentInfo> {
        self.order
            .iter()
            .filter_map(|id| self.documents.get(id))
            .map(|entry| DocumentInfo {
                id: entry.id,
                title: entry.document.title(),
                kind: entry.document.kind().to_string(),
                path: entry.path.clone(),
                dirty: entry.document.is_dirty(),
            })
            .collect()
    }

    /// Returns the open document IDs in tab order.
    pub fn document_ids(&self) -> &[DocumentId] {
        &self.order
    }

    /// Returns the number of open documents.
    pub fn document_count(&self) -> usize {
        self.documents.len()
    }

    /// Returns the stored path for a document, if it has one.
    pub fn document_path(&self, id: DocumentId) -> Option<&str> {
        self.documents
            .get(&id)
            .and_then(|entry| entry.path.as_deref())
    }

    /// Replaces the document body while keeping its ID and path.
    ///
    /// Clears that document's undo history and discards any pending edit.
    /// Returns `false` when `id` is not open.
    pub fn replace_document(&mut self, id: DocumentId, document: Box<dyn EditorDocument>) -> bool {
        let Some(entry) = self.documents.get_mut(&id) else {
            return false;
        };
        entry.document = document;
        self.history.entry(id).or_default().clear();
        self.pending = None;
        true
    }

    /// Updates the stored path of an open document.
    ///
    /// Does nothing when `id` is not open.
    pub fn set_document_path(&mut self, id: DocumentId, path: Option<String>) {
        if let Some(entry) = self.documents.get_mut(&id) {
            entry.path = path;
        }
    }

    /// Saves a document to its stored path, committing any pending edit first.
    ///
    /// Returns an error when the document is not open, has no path, or the
    /// document's save operation fails. On success the document is marked
    /// saved.
    pub fn save_document(&mut self, id: DocumentId) -> Result<(), String> {
        self.commit_edit("Edit");
        let path = self
            .documents
            .get(&id)
            .and_then(|entry| entry.path.clone())
            .ok_or_else(|| format!("{id} has no path"))?;
        let entry = self.documents.get_mut(&id).ok_or("document not found")?;
        entry.document.save_to(&path)?;
        entry.document.mark_saved();
        Ok(())
    }

    /// Saves the active document and returns its ID.
    ///
    /// Returns an error when there is no active document or saving fails.
    pub fn save_active(&mut self) -> Result<DocumentId, String> {
        let id = self.active.ok_or("no active document")?;
        self.save_document(id)?;
        Ok(id)
    }

    /// Saves every dirty open document in tab order and returns how many were
    /// saved.
    ///
    /// Commits any pending edit first. Stops at the first save error.
    pub fn save_all(&mut self) -> Result<usize, String> {
        self.commit_edit("Edit");
        let mut saved = 0;
        for id in self.order.clone() {
            if self
                .documents
                .get(&id)
                .is_some_and(|entry| entry.document.is_dirty())
            {
                self.save_document(id)?;
                saved += 1;
            }
        }
        Ok(saved)
    }

    // -- undo / redo -------------------------------------------------------

    /// Captures the active document before a mutation.
    ///
    /// Safe to call repeatedly; the first pending snapshot wins.
    pub fn begin_edit(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let Some(id) = self.active else {
            return;
        };
        let Some(entry) = self.documents.get(&id) else {
            return;
        };
        self.pending = Some(PendingEdit {
            document: id,
            revision: entry.document.state_revision(),
            before: entry.document.snapshot(),
        });
    }

    /// Closes a mutation and records an undo entry when the document changed.
    ///
    /// Returns `true` when an undo entry was recorded. Returns `false` when no
    /// edit was pending or the document's revision did not change.
    pub fn commit_edit(&mut self, label: impl Into<String>) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        let Some(entry) = self.documents.get(&pending.document) else {
            return false;
        };
        if entry.document.state_revision() == pending.revision {
            return false;
        }
        let after = entry.document.snapshot();
        self.history
            .entry(pending.document)
            .or_default()
            .record(UndoEntry::new(label, pending.before, after));
        true
    }

    /// Cancels an open mutation without recording it.
    pub fn cancel_edit(&mut self) {
        self.pending = None;
    }

    /// Discards an open live edit by restoring the document snapshot captured
    /// by [`begin_edit`](Self::begin_edit), without creating an undo entry.
    ///
    /// Returns `true` when a pending edit existed and was restored.
    pub fn revert_pending(&mut self) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        if let Some(entry) = self.documents.get_mut(&pending.document) {
            let _ = entry.document.restore(pending.before);
            return true;
        }
        false
    }

    /// Runs `edit` as one undoable command on the active document.
    ///
    /// Commits any existing pending edit first, then brackets the closure with
    /// [`begin_edit`](Self::begin_edit) and [`commit_edit`](Self::commit_edit).
    /// On error the pending edit is cancelled.
    pub fn edit(
        &mut self,
        label: impl Into<String>,
        edit: impl FnOnce(&mut dyn EditorDocument) -> Result<(), String>,
    ) -> Result<(), String> {
        self.commit_edit("Edit");
        self.begin_edit();
        let result = match self.active_document_mut() {
            Some(document) => edit(document),
            None => Err("no active document".to_string()),
        };
        match &result {
            Ok(()) => {
                self.commit_edit(label);
            }
            Err(_) => self.cancel_edit(),
        }
        result
    }

    /// Undoes the last command on the active document.
    ///
    /// Commits any pending edit first. Returns the label of the undone command,
    /// or `None` when there is nothing to undo. Errors when there is no active
    /// document or the document cannot restore the snapshot.
    pub fn undo(&mut self) -> Result<Option<String>, String> {
        self.commit_edit("Edit");
        let id = self.active.ok_or("no active document")?;
        let Some(entry) = self.documents.get_mut(&id) else {
            return Err("document not found".to_string());
        };
        let Some(history) = self.history.get_mut(&id) else {
            return Ok(None);
        };
        history.undo(entry.document.as_mut())
    }

    /// Redoes the next command on the active document.
    ///
    /// Commits any pending edit first. Returns the label of the redone command,
    /// or `None` when there is nothing to redo. Errors when there is no active
    /// document or the document cannot restore the snapshot.
    pub fn redo(&mut self) -> Result<Option<String>, String> {
        self.commit_edit("Edit");
        let id = self.active.ok_or("no active document")?;
        let Some(entry) = self.documents.get_mut(&id) else {
            return Err("document not found".to_string());
        };
        let Some(history) = self.history.get_mut(&id) else {
            return Ok(None);
        };
        history.redo(entry.document.as_mut())
    }

    /// Returns `true` when the active document has a command to undo.
    pub fn can_undo(&self) -> bool {
        self.active
            .and_then(|id| self.history.get(&id))
            .is_some_and(UndoStack::can_undo)
    }

    /// Returns `true` when the active document has a command to redo.
    pub fn can_redo(&self) -> bool {
        self.active
            .and_then(|id| self.history.get(&id))
            .is_some_and(UndoStack::can_redo)
    }

    /// Returns the label of the next command that would be undone on the
    /// active document.
    pub fn undo_label(&self) -> Option<&str> {
        self.active
            .and_then(|id| self.history.get(&id))
            .and_then(UndoStack::undo_label)
    }

    /// Returns the label of the next command that would be redone on the
    /// active document.
    pub fn redo_label(&self) -> Option<&str> {
        self.active
            .and_then(|id| self.history.get(&id))
            .and_then(UndoStack::redo_label)
    }

    /// Returns the undo stack associated with a document ID.
    pub fn history(&self, id: DocumentId) -> Option<&UndoStack> {
        self.history.get(&id)
    }

    // -- selection and properties -----------------------------------------

    /// Returns the active document's selection, or an empty selection when no
    /// document is active.
    pub fn selection(&self) -> Selection {
        self.active_document()
            .map(EditorDocument::selection)
            .unwrap_or_default()
    }

    /// Commits any pending edit and replaces the active document's selection.
    ///
    /// Selection changes themselves do not create undo entries.
    pub fn select(&mut self, selection: Selection) {
        self.commit_edit("Edit");
        if let Some(document) = self.active_document_mut() {
            document.set_selection(selection);
        }
    }

    /// Selects a single item on the active document.
    pub fn select_one(&mut self, id: impl Into<String>) {
        self.select(Selection::single(id));
    }

    /// Returns the active document's outliner rows, or an empty list when no
    /// document is active.
    pub fn outliner(&self) -> Vec<OutlinerItem> {
        self.active_document()
            .map(EditorDocument::outliner)
            .unwrap_or_default()
    }

    /// Returns the active document's property descriptors for its current
    /// selection, or an empty list when no document is active.
    pub fn properties(&self) -> Vec<PropertyDescriptor> {
        self.active_document()
            .map(EditorDocument::properties)
            .unwrap_or_default()
    }

    /// Applies a property edit on the active document as an undoable command
    /// labelled `"Set <id>"`.
    pub fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        let label = format!("Set {id}");
        self.edit(label, |document| document.set_property(id, value))
    }

    /// Applies a structural command on the active document as an undoable
    /// command labelled with the command's debug name.
    pub fn run_command(&mut self, command: crate::document::EditorCommand) -> Result<(), String> {
        self.edit(format!("{command:?}"), |document| document.command(command))
    }

    /// Applies a property without closing the current undo group.
    ///
    /// The editor calls this for live text edits and drags, then commits the
    /// group when the interaction ends.
    pub fn set_property_live(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        self.begin_edit();
        match self.active_document_mut() {
            Some(document) => document.set_property(id, value),
            None => Err("no active document".to_string()),
        }
    }

    /// Closes the current undo group if the document changed.
    pub fn commit_pending(&mut self, label: impl Into<String>) -> bool {
        self.commit_edit(label)
    }

    /// Returns diagnostics from the active document followed by shell-level
    /// diagnostics.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = self
            .active_document()
            .map(EditorDocument::diagnostics)
            .unwrap_or_default();
        diagnostics.extend(self.diagnostics.iter().cloned());
        diagnostics
    }

    /// Appends a shell-level diagnostic, retaining at most 64 entries.
    ///
    /// When full, the oldest shell diagnostic is dropped.
    pub fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
        if self.diagnostics.len() > 64 {
            self.diagnostics.remove(0);
        }
    }

    /// Removes all shell-level diagnostics.
    ///
    /// Diagnostics reported by the active document are unaffected.
    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    // -- panels, project, preview -----------------------------------------

    /// Returns a shared reference to the panel registry.
    pub fn panels(&self) -> &PanelRegistry {
        &self.panels
    }

    /// Returns a mutable reference to the panel registry.
    pub fn panels_mut(&mut self) -> &mut PanelRegistry {
        &mut self.panels
    }

    /// Registers or replaces a panel descriptor in the panel registry.
    pub fn register_panel(&mut self, panel: PanelDescriptor) {
        self.panels.register(panel);
    }

    /// Returns a shared reference to the current editor project.
    pub fn project(&self) -> &EditorProject {
        &self.project
    }

    /// Returns a mutable reference to the current editor project.
    pub fn project_mut(&mut self) -> &mut EditorProject {
        &mut self.project
    }

    /// Replaces the current editor project.
    pub fn set_project(&mut self, project: EditorProject) {
        self.project = project;
    }

    /// Synchronizes the project's document list with the open documents.
    ///
    /// Adds an [`EditorProjectDocument`] entry for each open document that has
    /// a path, and sets [`open_documents`](EditorProject::open_documents) to
    /// the current tab order.
    pub fn sync_project_documents(&mut self) {
        for info in self.documents() {
            let Some(path) = info.path else {
                continue;
            };
            self.project.add_document(EditorProjectDocument {
                id: info.id.to_string(),
                title: info.title,
                kind: info.kind,
                path,
            });
        }
        self.project.open_documents = self.order.iter().map(|id| id.to_string()).collect();
    }

    /// Returns a shared reference to the preview surface state.
    pub fn preview(&self) -> &PreviewSurface {
        &self.preview
    }

    /// Returns a mutable reference to the preview surface state.
    pub fn preview_mut(&mut self) -> &mut PreviewSurface {
        &mut self.preview
    }

    /// Selects a preview device preset and resets zoom and pan to defaults.
    pub fn set_device(&mut self, device: DevicePreset) {
        self.preview.set_device(device);
    }

    /// Returns all panels assigned to the given region, in registry order.
    pub fn horizontal_panels(&self, region: crate::panel::PanelRegion) -> Vec<&PanelDescriptor> {
        self.panels.panels_in(region).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{
        Diagnostic, OutlinerItem, PropertyDescriptor, PropertyKind, PropertyValue, Selection,
    };

    #[derive(Clone, Debug, Default, PartialEq)]
    struct State {
        value: String,
        revision: u64,
        dirty: bool,
        selection: Selection,
    }

    struct DummyDocument {
        state: State,
    }

    impl DummyDocument {
        fn new(value: &str) -> Self {
            Self {
                state: State {
                    value: value.into(),
                    ..Default::default()
                },
            }
        }

        fn bump(&mut self) {
            self.state.revision += 1;
            self.state.dirty = true;
        }
    }

    impl EditorDocument for DummyDocument {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }

        fn kind(&self) -> &'static str {
            "dummy"
        }

        fn title(&self) -> String {
            format!("Dummy {}", self.state.value)
        }

        fn snapshot(&self) -> Snapshot {
            Snapshot::new(self.state.clone())
        }

        fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
            self.state = snapshot.get::<State>().ok_or("bad snapshot")?;
            Ok(())
        }

        fn state_revision(&self) -> u64 {
            self.state.revision
        }

        fn is_dirty(&self) -> bool {
            self.state.dirty
        }

        fn mark_saved(&mut self) {
            self.state.dirty = false;
        }

        fn save_to(&mut self, _path: &str) -> Result<(), String> {
            Ok(())
        }

        fn outliner(&self) -> Vec<OutlinerItem> {
            vec![OutlinerItem::new("root", &self.state.value, 0)]
        }

        fn selection(&self) -> Selection {
            self.state.selection.clone()
        }

        fn set_selection(&mut self, selection: Selection) {
            self.state.selection = selection;
        }

        fn properties(&self) -> Vec<PropertyDescriptor> {
            vec![PropertyDescriptor::new(
                "value",
                "Value",
                "General",
                PropertyValue::Text(self.state.value.clone()),
                PropertyKind::Text,
            )]
        }

        fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
            if id != "value" {
                return Err(format!("unknown property {id}"));
            }
            self.state.value = value.text().unwrap_or_default().to_string();
            self.bump();
            Ok(())
        }

        fn diagnostics(&self) -> Vec<Diagnostic> {
            vec![Diagnostic::info("dummy")]
        }
    }

    #[test]
    fn property_edits_are_undoable() {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(DummyDocument::new("first")), None);
        shell
            .set_property("value", PropertyValue::Text("second".into()))
            .unwrap();
        assert_eq!(shell.active_document().unwrap().title(), "Dummy second");
        assert!(shell.can_undo());
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Set value"));
        assert_eq!(shell.active_document().unwrap().title(), "Dummy first");
        assert!(shell.can_redo());
        shell.redo().unwrap();
        assert_eq!(shell.active_document().unwrap().title(), "Dummy second");
    }

    #[test]
    fn undo_commits_a_pending_live_edit_first() {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(DummyDocument::new("first")), None);
        shell
            .set_property_live("value", PropertyValue::Text("second".into()))
            .unwrap();
        assert_eq!(shell.active_document().unwrap().title(), "Dummy second");
        assert!(shell.undo().unwrap().is_some());
        assert_eq!(shell.active_document().unwrap().title(), "Dummy first");
    }

    #[test]
    fn no_op_edits_do_not_create_history() {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(DummyDocument::new("same")), None);
        shell.begin_edit();
        assert!(!shell.commit_edit("nothing"));
        assert!(!shell.can_undo());
    }

    #[test]
    fn closing_the_active_document_activates_another() {
        let mut shell = EditorShell::new();
        let first = shell.open_document(Box::new(DummyDocument::new("a")), None);
        let second = shell.open_document(Box::new(DummyDocument::new("b")), None);
        assert_eq!(shell.active_id(), Some(second));
        assert!(shell.close_document(second));
        assert_eq!(shell.active_id(), Some(first));
        assert_eq!(shell.document_count(), 1);
    }

    #[test]
    fn selection_does_not_create_undo_entries() {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(DummyDocument::new("a")), None);
        shell.select_one("root");
        assert_eq!(shell.selection().primary(), Some("root"));
        assert!(!shell.can_undo());
    }

    #[test]
    fn selection_toggle_adds_removes_and_promotes_primary() {
        let mut selection = Selection::single("a");
        selection.toggle("b");
        assert_eq!(selection.ids(), ["a", "b"]);
        assert_eq!(selection.primary(), Some("b"));

        selection.toggle("b");
        assert_eq!(selection.ids(), ["a"]);
        assert_eq!(selection.primary(), Some("a"));

        selection.toggle("a");
        assert!(selection.is_empty());
        assert_eq!(selection.primary(), None);
    }

    #[test]
    fn project_sync_records_open_documents_with_paths() {
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(DummyDocument::new("a")),
            Some("Assets/a.ron".into()),
        );
        shell.sync_project_documents();
        assert_eq!(shell.project().documents.len(), 1);
        assert_eq!(shell.project().documents[0].path, "Assets/a.ron");
    }

    #[test]
    fn diagnostics_include_document_and_shell_entries() {
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(DummyDocument::new("a")), None);
        shell.push_diagnostic(Diagnostic::warning("shell warning"));
        let diagnostics = shell.diagnostics();
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[1].message, "shell warning");
    }
}
