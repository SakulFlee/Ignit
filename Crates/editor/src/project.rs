//! Project layout persistence.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use ignit_serialization::DocumentFormat;

/// One document entry in an editor project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorProjectDocument {
    /// Stable document identifier, matching the shell's active document IDs.
    pub id: String,
    /// Human-readable document title.
    pub title: String,
    /// Document kind, such as `"ui"` or `"scene"`.
    pub kind: String,
    /// Path to the document, relative to the project root unless absolute.
    pub path: String,
}

/// Serializable editor project.
///
/// The project records the document list, which documents are open, and
/// optional serialized editor state. It round-trips through any
/// [`DocumentFormat`] supported by `ignit_serialization`, with RON as the
/// canonical format. Missing fields default when deserializing.
///
/// # Example
///
/// ```
/// use std::path::PathBuf;
///
/// use ignit_editor::{EditorProject, EditorProjectDocument};
///
/// let mut project = EditorProject::new("Demo", "Examples/demo");
/// project.add_document(EditorProjectDocument {
///     id: "ui".into(),
///     title: "HUD".into(),
///     kind: "ui".into(),
///     path: "Assets/hud.ui.ron".into(),
/// });
/// project.open_documents.push("ui".into());
///
/// let source = project.to_ron().unwrap();
/// let parsed = EditorProject::from_ron(&source).unwrap();
/// assert_eq!(parsed, project);
/// assert_eq!(
///     project.resolve("Assets/hud.ui.ron"),
///     PathBuf::from("Examples/demo/Assets/hud.ui.ron")
/// );
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorProject {
    /// Project display name.
    pub name: String,
    /// Project root directory used to resolve relative document paths.
    pub root: String,
    /// All documents known to the project.
    pub documents: Vec<EditorProjectDocument>,
    /// Document IDs that were open when the project was saved.
    pub open_documents: Vec<String>,
    /// Serialized UI dock layout, when the project has one.
    pub dock_layout: Option<String>,
    /// Active theme name for UI projects.
    pub theme: Option<String>,
    /// Serialized editor chrome state (panel sizes, recent files, ...).
    pub editor_state: Option<String>,
}

impl EditorProject {
    /// Creates an empty project with the given name and root directory.
    pub fn new(name: impl Into<String>, root: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            root: root.into(),
            ..Default::default()
        }
    }

    /// Parses a project from `source` in the given document format.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        format.parse(source)
    }

    /// Serializes the project into `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        format.serialize(self)
    }

    /// Parses a project from RON source text.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Serializes the project as pretty-printed RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Saves the project to `path` using the format selected from its extension.
    ///
    /// The write is atomic: contents go to a sibling temporary file and are
    /// renamed into place, creating parent directories if necessary.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        let source = self.to_source(DocumentFormat::from_path(path))?;
        atomic_write(path, &source).map_err(|error| error.to_string())
    }

    /// Loads a project from `path` using the format selected from its extension.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
        Self::from_source(&source, DocumentFormat::from_path(path))
    }

    /// Adds a document, replacing any existing entry with the same ID.
    pub fn add_document(&mut self, document: EditorProjectDocument) {
        if let Some(existing) = self
            .documents
            .iter_mut()
            .find(|existing| existing.id == document.id)
        {
            *existing = document;
        } else {
            self.documents.push(document);
        }
    }

    /// Removes a document and drops its ID from [`open_documents`](Self::open_documents).
    pub fn remove_document(&mut self, id: &str) {
        self.documents.retain(|document| document.id != id);
        self.open_documents.retain(|document| document != id);
    }

    /// Resolves a document path against the project root.
    ///
    /// Absolute paths, and paths in a project with an empty root, are returned
    /// unchanged; relative paths are joined to [`root`](Self::root).
    pub fn resolve(&self, relative: &str) -> PathBuf {
        let path = Path::new(relative);
        if path.is_absolute() || self.root.is_empty() {
            path.to_path_buf()
        } else {
            Path::new(&self.root).join(path)
        }
    }
}

/// Writes a file through a sibling temporary file and renames it into place.
///
/// Parent directories are created when missing. On failure the temporary file
/// is removed when possible.
///
/// ```no_run
/// # use std::path::Path;
/// # use ignit_editor::atomic_write;
/// atomic_write(Path::new("Examples/demo/project.ron"), "(name: \"Demo\")").unwrap();
/// ```
pub fn atomic_write(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut temporary = path.to_path_buf();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());
    temporary.set_file_name(format!(".{file_name}.tmp"));
    fs::write(&temporary, contents)?;
    #[cfg(windows)]
    {
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trips_through_ron() {
        let mut project = EditorProject::new("Demo", "Examples/demo");
        project.add_document(EditorProjectDocument {
            id: "ui".into(),
            title: "HUD".into(),
            kind: "ui".into(),
            path: "Assets/hud.ui.ron".into(),
        });
        project.open_documents.push("ui".into());
        let source = project.to_ron().unwrap();
        let parsed = EditorProject::from_ron(&source).unwrap();
        assert_eq!(parsed, project);
    }

    #[test]
    fn project_round_trips_through_every_format() {
        let mut project = EditorProject::new("Demo", "Examples/demo");
        project.add_document(EditorProjectDocument {
            id: "ui".into(),
            title: "HUD".into(),
            kind: "ui".into(),
            path: "Assets/hud.ui.json".into(),
        });
        project.open_documents.push("ui".into());
        project.dock_layout = Some("(root: Leaf(window: None))".into());
        project.theme = Some("dark".into());
        project.editor_state = Some("{\"panel\": 1}".into());
        for format in DocumentFormat::ALL {
            let source = project
                .to_source(format)
                .unwrap_or_else(|error| panic!("{}: {error}", format.name()));
            let parsed = EditorProject::from_source(&source, format)
                .unwrap_or_else(|error| panic!("{}: {error}\n{source}", format.name()));
            assert_eq!(parsed, project, "{}", format.name());
        }
    }

    #[test]
    fn atomic_write_replaces_the_target() {
        let directory = std::env::temp_dir().join(format!(
            "ignit-editor-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("project.ron");
        atomic_write(&path, "first").unwrap();
        atomic_write(&path, "second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn relative_paths_resolve_against_the_project_root() {
        let project = EditorProject::new("Demo", "/tmp/demo");
        assert_eq!(
            project.resolve("Assets/a.ron"),
            PathBuf::from("/tmp/demo/Assets/a.ron")
        );
        assert_eq!(project.resolve("/abs/a.ron"), PathBuf::from("/abs/a.ron"));
    }
}
