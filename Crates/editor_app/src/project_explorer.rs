//! Project Explorer asset indexing, filtering, and drop planning.
//!
//! The index wraps the platform-agnostic [`AssetCatalog`] from
//! `ignit_file_manager`, so desktop, Android, iOS, and manifest-backed web
//! sources share one logical runtime view. Runtime assets under arbitrary
//! folders are included; the authoring-only `Sources/` tree is excluded.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use ignit_file_manager::{AssetCatalog, FileManager};

/// A classified runtime asset kind used by the Project Explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    /// glTF model (`.glb` or `.gltf`).
    Model,
    /// Image texture (`.png`, `.jpg`, `.dds`, and related formats).
    Texture,
    /// Scene document (`.ron`, `.json`, `.toml`, `.yaml`, `.yml`).
    Scene,
    /// UI document (`.ui.ron`, `.ui.json`, `.ui.toml`, `.ui.yaml`, `.ui.yml`).
    UiDocument,
    /// Audio clip (`.ogg`, `.wav`, `.mp3`, `.flac`, and related formats).
    Audio,
    /// Material document (`.material.ron`, `.mat.ron`, and related formats).
    Material,
    /// Any other runtime asset.
    Other,
}

impl AssetKind {
    /// User-facing kind name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Model => "glTF model",
            Self::Texture => "Texture",
            Self::Scene => "Scene",
            Self::UiDocument => "UI document",
            Self::Audio => "Audio",
            Self::Material => "Material",
            Self::Other => "File",
        }
    }

    /// Compact badge shown in Project Explorer rows.
    pub fn badge(self) -> &'static str {
        match self {
            Self::Model => "GLTF",
            Self::Texture => "TEX",
            Self::Scene => "SCN",
            Self::UiDocument => "UI",
            Self::Audio => "AUD",
            Self::Material => "MAT",
            Self::Other => "FILE",
        }
    }

    /// Classifies an asset path by its extension and document suffix.
    pub fn from_path(path: &str) -> Self {
        let lower = path.replace('\\', "/").to_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        if is_ui_document_name(name) {
            return Self::UiDocument;
        }
        if is_material_name(name) {
            return Self::Material;
        }
        let extension = Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        match extension {
            "glb" | "gltf" => Self::Model,
            "png" | "jpg" | "jpeg" | "bmp" | "tga" | "dds" | "ktx2" | "webp" => Self::Texture,
            "ogg" | "wav" | "mp3" | "flac" | "aac" | "m4a" => Self::Audio,
            "ron" | "json" | "toml" | "yaml" | "yml" => Self::Scene,
            _ => Self::Other,
        }
    }
}

fn is_ui_document_name(name: &str) -> bool {
    [".ui.ron", ".ui.json", ".ui.toml", ".ui.yaml", ".ui.yml"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

fn is_material_name(name: &str) -> bool {
    [
        ".material.ron",
        ".material.json",
        ".material.toml",
        ".material.yaml",
        ".material.yml",
        ".mat.ron",
        ".mat.json",
        ".mat.toml",
        ".mat.yaml",
        ".mat.yml",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

/// One indexed runtime asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetEntry {
    /// Asset path relative to the `Assets/` root, using forward slashes.
    pub path: String,
    /// File name shown in an asset list.
    pub name: String,
    /// Classification derived from the file name.
    pub kind: AssetKind,
}

impl AssetEntry {
    fn new(path: String) -> Self {
        let name = path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&path)
            .to_string();
        let kind = AssetKind::from_path(&path);
        Self { path, name, kind }
    }
}

/// One row in the Project Explorer list: either a direct child folder or a
/// classified file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectExplorerItem {
    /// A folder below the currently browsed folder.
    Folder {
        /// Folder path relative to the `Assets/` root.
        path: String,
        /// Folder name without its parent path.
        name: String,
    },
    /// A runtime asset file.
    File(AssetEntry),
}

impl ProjectExplorerItem {
    /// Full path relative to the `Assets/` root.
    pub fn path(&self) -> &str {
        match self {
            Self::Folder { path, .. } => path,
            Self::File(entry) => &entry.path,
        }
    }

    /// Display name without its parent path.
    pub fn name(&self) -> &str {
        match self {
            Self::Folder { name, .. } => name,
            Self::File(entry) => &entry.name,
        }
    }

    /// Asset kind for a file row, or `None` for folders.
    pub fn kind(&self) -> Option<AssetKind> {
        match self {
            Self::Folder { .. } => None,
            Self::File(entry) => Some(entry.kind),
        }
    }

    /// Whether this row is a folder.
    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

/// One folder in the Project Explorer hierarchy tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetFolder {
    /// Folder path relative to the `Assets/` root; empty for the root.
    pub path: String,
    /// Display name (`Assets` for the root).
    pub name: String,
    /// Nesting depth starting at 0 for the root.
    pub depth: usize,
}

/// Cached recursive asset index for the Project Explorer.
#[derive(Clone, Debug, Default)]
pub struct ProjectAssetIndex {
    catalog: AssetCatalog,
    entries: Vec<AssetEntry>,
    signature: String,
    error: Option<String>,
    last_checked: Option<Instant>,
}

impl ProjectAssetIndex {
    /// Indexed runtime entries, sorted by logical path.
    pub fn entries(&self) -> &[AssetEntry] {
        &self.entries
    }

    /// Underlying platform-agnostic runtime catalog.
    pub fn catalog(&self) -> &AssetCatalog {
        &self.catalog
    }

    /// Whether `path` exists as a file or an explicit/derived folder.
    pub fn path_exists(&self, path: &str) -> bool {
        self.contains(path) || self.folders().iter().any(|folder| folder.path == path)
    }

    /// Last scan error, if the asset backend could not be listed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Signature describing the current catalog paths and available metadata.
    pub fn signature(&self) -> &str {
        &self.signature
    }

    /// Last time the index was scanned or checked.
    pub fn last_checked(&self) -> Option<Instant> {
        self.last_checked
    }

    /// Builds an index from already-listed logical paths, without metadata.
    pub fn from_paths<I>(paths: I) -> Self
    where
        I: IntoIterator<Item = String>,
    {
        match AssetCatalog::from_logical_paths(paths) {
            Ok(catalog) => Self::from_catalog(catalog),
            Err(error) => Self::with_error(error.to_string()),
        }
    }

    /// Builds an explorer index from a validated runtime asset catalog.
    pub fn from_catalog(catalog: AssetCatalog) -> Self {
        let entries = catalog
            .entries()
            .iter()
            .map(|entry| AssetEntry::new(entry.logical_path.clone()))
            .collect();
        Self {
            signature: catalog.signature(),
            catalog,
            entries,
            error: None,
            last_checked: Some(Instant::now()),
        }
    }

    /// Builds an index from the global or custom [`FileManager`].
    pub fn scan(manager: &FileManager) -> Self {
        match manager.asset_catalog() {
            Ok(catalog) => Self::from_catalog(catalog),
            Err(error) => Self::with_error(error.to_string()),
        }
    }

    /// Builds an index that reports an error and contains no entries.
    pub fn with_error(message: impl Into<String>) -> Self {
        Self {
            catalog: AssetCatalog::default(),
            entries: Vec::new(),
            signature: "error".to_string(),
            error: Some(message.into()),
            last_checked: Some(Instant::now()),
        }
    }

    /// Re-scans the asset catalog. Returns true when the index changed.
    pub fn refresh(&mut self, manager: &FileManager) -> bool {
        let previous = self.signature.clone();
        let previous_error = self.error.clone();
        let previous_count = self.entries.len();
        let next = Self::scan(manager);
        let changed = next.signature != previous
            || next.error != previous_error
            || next.entries.len() != previous_count;
        *self = next;
        changed
    }

    /// Re-scans when `interval` has elapsed since the last check.
    ///
    /// The cached entries stay in use between checks; path additions, removals,
    /// and desktop mtime changes invalidate the cache on the next check.
    pub fn refresh_if_stale(
        &mut self,
        manager: &FileManager,
        now: Instant,
        interval: Duration,
    ) -> bool {
        if self
            .last_checked
            .is_some_and(|checked| now.duration_since(checked) < interval)
        {
            return false;
        }
        self.refresh(manager)
    }

    /// Paths of all indexed entries of one kind, sorted by path.
    pub fn entries_of_kind(&self, kind: AssetKind) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// Whether `path` exists in the cached index.
    pub fn contains(&self, path: &str) -> bool {
        self.entries
            .binary_search_by(|entry| entry.path.as_str().cmp(path))
            .is_ok()
    }

    /// Hierarchy of every folder implied by the indexed asset paths.
    ///
    /// The root `Assets` folder is always first, followed by nested folders in
    /// deterministic path order.
    pub fn folders(&self) -> Vec<AssetFolder> {
        let mut folders = BTreeSet::new();
        folders.insert(String::new());
        for folder in self.catalog.folders() {
            folders.insert(folder.clone());
        }
        for entry in &self.entries {
            let mut current = String::new();
            let segments: Vec<&str> = entry.path.split('/').collect();
            for segment in segments.iter().take(segments.len().saturating_sub(1)) {
                if !current.is_empty() {
                    current.push('/');
                }
                current.push_str(segment);
                folders.insert(current.clone());
            }
        }
        folders
            .into_iter()
            .map(|path| {
                let name = if path.is_empty() {
                    "Assets".to_string()
                } else {
                    path.rsplit('/').next().unwrap_or(&path).to_string()
                };
                let depth = if path.is_empty() {
                    0
                } else {
                    path.matches('/').count() + 1
                };
                AssetFolder { path, name, depth }
            })
            .collect()
    }

    /// File cards shown in the grid for a selected `folder` and search query.
    ///
    /// With no query, every file below the selected folder (recursively) is
    /// included; the root shows the whole catalog. A non-empty query searches
    /// all indexed assets.
    pub fn files_for_view(&self, folder: &str, filter: &str) -> Vec<AssetEntry> {
        let folder = normalize_folder(folder);
        let filter = filter.trim().to_lowercase();
        if !filter.is_empty() {
            return self
                .entries
                .iter()
                .filter(|entry| {
                    entry.path.to_lowercase().contains(&filter)
                        || entry.name.to_lowercase().contains(&filter)
                })
                .cloned()
                .collect();
        }
        if folder.is_empty() {
            return self.entries.clone();
        }
        let prefix = format!("{folder}/");
        self.entries
            .iter()
            .filter(|entry| entry.path.starts_with(&prefix))
            .cloned()
            .collect()
    }

    /// Rows for the explorer view at `folder` with an optional search query.
    ///
    /// Without a query the view shows direct child folders and files. A
    /// non-empty query searches every indexed path recursively.
    pub fn items_for_view(&self, folder: &str, filter: &str) -> Vec<ProjectExplorerItem> {
        let folder = normalize_folder(folder);
        let filter = filter.trim().to_lowercase();
        let mut folders = BTreeSet::new();
        let mut files = Vec::new();
        if !filter.is_empty() {
            for entry in &self.entries {
                if entry.path.to_lowercase().contains(&filter)
                    || entry.name.to_lowercase().contains(&filter)
                {
                    files.push(entry.clone());
                }
            }
        } else {
            let prefix = if folder.is_empty() {
                String::new()
            } else {
                format!("{folder}/")
            };
            for candidate in self.folders() {
                if candidate.path == folder {
                    continue;
                }
                let Some(rest) = candidate.path.strip_prefix(&prefix) else {
                    continue;
                };
                if !rest.is_empty() && !rest.contains('/') {
                    folders.insert(candidate.path);
                }
            }
            for entry in &self.entries {
                let Some(rest) = entry.path.strip_prefix(&prefix) else {
                    continue;
                };
                if let Some((child, _)) = rest.split_once('/') {
                    let path = if folder.is_empty() {
                        child.to_string()
                    } else {
                        format!("{folder}/{child}")
                    };
                    folders.insert(path);
                } else if !rest.is_empty() {
                    files.push(entry.clone());
                }
            }
        }
        let mut items: Vec<ProjectExplorerItem> = folders
            .into_iter()
            .map(|path| {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                ProjectExplorerItem::Folder { path, name }
            })
            .collect();
        items.extend(files.into_iter().map(ProjectExplorerItem::File));
        items
    }
}

fn normalize_folder(folder: &str) -> String {
    folder
        .replace('\\', "/")
        .trim_matches('/')
        .trim()
        .to_string()
}

pub(crate) fn validate_asset_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
    {
        return Err(format!("invalid asset name '{name}'"));
    }
    Ok(name)
}

fn join_asset_path(folder: &str, name: &str) -> String {
    let folder = normalize_folder(folder);
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// Creates a folder under `folder` on a mutable asset backend.
pub fn create_asset_folder(
    manager: &FileManager,
    folder: &str,
    name: &str,
) -> Result<String, String> {
    let name = validate_asset_name(name)?;
    let path = join_asset_path(folder, name);
    if manager.asset_exists(&path) {
        return Err(format!("'{path}' already exists"));
    }
    manager
        .create_asset_dir(&path)
        .map_err(|error| error.to_string())?;
    Ok(path)
}

/// Renames the final component of `path` on a mutable asset backend.
pub fn rename_asset_path(
    manager: &FileManager,
    path: &str,
    new_name: &str,
) -> Result<String, String> {
    let new_name = validate_asset_name(new_name)?;
    let parent = path
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("");
    let destination = join_asset_path(parent, new_name);
    if destination == path {
        return Err("name is unchanged".to_string());
    }
    if manager.asset_exists(&destination) {
        return Err(format!("'{destination}' already exists"));
    }
    manager
        .rename_asset(path, &destination)
        .map_err(|error| error.to_string())?;
    Ok(destination)
}

/// Removes a file or folder from a mutable asset backend.
pub fn delete_asset_path(manager: &FileManager, path: &str) -> Result<(), String> {
    manager
        .remove_asset(path)
        .map_err(|error| error.to_string())
}

/// Moves a file or folder into `target_folder` on a mutable asset backend.
pub fn move_asset_path(
    manager: &FileManager,
    path: &str,
    target_folder: &str,
) -> Result<String, String> {
    let destination = sibling_path_in_folder(path, target_folder)?;
    if destination == path {
        return Err("already in this folder".to_string());
    }
    manager
        .rename_asset(path, &destination)
        .map_err(|error| error.to_string())?;
    Ok(destination)
}

/// Copies a file or folder into `target_folder` on a mutable asset backend.
pub fn copy_asset_path(
    manager: &FileManager,
    path: &str,
    target_folder: &str,
) -> Result<String, String> {
    let destination = sibling_path_in_folder(path, target_folder)?;
    if destination == path {
        return Err("already in this folder".to_string());
    }
    manager
        .copy_asset(path, &destination)
        .map_err(|error| error.to_string())?;
    Ok(destination)
}

fn sibling_path_in_folder(path: &str, target_folder: &str) -> Result<String, String> {
    let name = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("invalid asset path '{path}'"))?;
    Ok(join_asset_path(target_folder, name))
}

/// Drop target categories resolved by the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTargetKind {
    /// The active 3D scene viewport.
    Viewport,
    /// The Model Preview material area.
    MaterialPreview,
    /// One material channel slot.
    MaterialChannel {
        /// Channel key such as `base_color` or `normal`.
        channel: String,
    },
    /// No valid drop target.
    None,
}

/// Action produced by validating a dragged asset against a drop target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropAction {
    /// Import a glTF model at the drop position.
    ImportModel,
    /// Assign a texture to a channel, or to base colour for preview drops.
    AssignTexture {
        /// Target channel key.
        channel: String,
    },
    /// Add a UI scene document as a layer on the active 3D or 2D scene.
    AddSceneLayer,
    /// The drop is not allowed; the message is shown in the status line.
    Rejected(String),
}

/// Texture-capable PBR channel keys.
pub const TEXTURE_CHANNELS: [&str; 6] = [
    "base_color",
    "metallic",
    "roughness",
    "normal",
    "occlusion",
    "emissive",
];

/// Validates a dragged asset kind against a drop target.
pub fn resolve_drop(kind: AssetKind, target: DropTargetKind) -> DropAction {
    match (kind, target) {
        (AssetKind::Model, DropTargetKind::Viewport) => DropAction::ImportModel,
        (AssetKind::Texture, DropTargetKind::MaterialChannel { channel })
            if TEXTURE_CHANNELS.contains(&channel.as_str()) =>
        {
            DropAction::AssignTexture { channel }
        }
        (AssetKind::Texture, DropTargetKind::MaterialChannel { channel }) => {
            DropAction::Rejected(format!("'{channel}' cannot take a texture"))
        }
        (AssetKind::Texture, DropTargetKind::MaterialPreview | DropTargetKind::Viewport) => {
            DropAction::AssignTexture {
                channel: "base_color".to_string(),
            }
        }
        (AssetKind::UiDocument | AssetKind::Scene, DropTargetKind::Viewport) => {
            DropAction::AddSceneLayer
        }
        (
            AssetKind::Model,
            DropTargetKind::MaterialPreview | DropTargetKind::MaterialChannel { .. },
        ) => DropAction::Rejected("Drop glTF models on the 3D viewport".to_string()),
        (AssetKind::Model, DropTargetKind::None) => {
            DropAction::Rejected("Drop glTF models on the 3D viewport".to_string())
        }
        (AssetKind::Texture, DropTargetKind::None) => {
            DropAction::Rejected("Drop textures on a texture slot or preview".to_string())
        }
        _ => DropAction::Rejected(
            "Only glTF models, textures, and UI scenes can be dragged into the viewport"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_file_manager::{DesktopAssetSource, DirStorage, Storage};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ignit_project_explorer_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn classifies_assets_by_extension_and_suffix() {
        assert_eq!(AssetKind::from_path("Props/Crate.glb"), AssetKind::Model);
        assert_eq!(AssetKind::from_path("Props/Crate.GLTF"), AssetKind::Model);
        assert_eq!(
            AssetKind::from_path("Art/Env/marble_albedo.png"),
            AssetKind::Texture
        );
        assert_eq!(
            AssetKind::from_path("Art/Textures/sign.dds"),
            AssetKind::Texture
        );
        assert_eq!(
            AssetKind::from_path("Scenes/level_one.ron"),
            AssetKind::Scene
        );
        assert_eq!(
            AssetKind::from_path("Ui/Hud/editor_demo.ui.ron"),
            AssetKind::UiDocument
        );
        assert_eq!(AssetKind::from_path("Audio/room.ogg"), AssetKind::Audio);
        assert_eq!(
            AssetKind::from_path("Materials/brass.material.ron"),
            AssetKind::Material
        );
        assert_eq!(
            AssetKind::from_path("Materials/brass.mat.json"),
            AssetKind::Material
        );
        assert_eq!(AssetKind::from_path("Shaders/foo.wgsl"), AssetKind::Other);
    }

    #[test]
    fn builds_recursive_folder_and_file_rows() {
        let index = ProjectAssetIndex::from_paths(vec![
            "Models/Robots/Drone.glb".to_string(),
            "Models/Crate.glb".to_string(),
            "Textures/Metal/plate.png".to_string(),
            "Scenes/demo.ron".to_string(),
            "Sources/Raw/Crate.blend".to_string(),
        ]);
        assert_eq!(
            index
                .entries()
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Models/Crate.glb",
                "Models/Robots/Drone.glb",
                "Scenes/demo.ron",
                "Textures/Metal/plate.png"
            ]
        );
        let root = index.items_for_view("", "");
        assert_eq!(
            root.iter()
                .map(ProjectExplorerItem::path)
                .collect::<Vec<_>>(),
            vec!["Models", "Scenes", "Textures"]
        );
        assert!(root.iter().all(ProjectExplorerItem::is_folder));

        let models = index.items_for_view("Models", "");
        assert_eq!(
            models
                .iter()
                .map(ProjectExplorerItem::path)
                .collect::<Vec<_>>(),
            vec!["Models/Robots", "Models/Crate.glb"]
        );
        assert_eq!(models[1].kind(), Some(AssetKind::Model));
        assert_eq!(models[1].name(), "Crate.glb");

        let nested = index.items_for_view("Models/Robots", "");
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].path(), "Models/Robots/Drone.glb");

        let searched = index.items_for_view("", "ROBOT");
        assert_eq!(searched.len(), 1);
        assert_eq!(searched[0].path(), "Models/Robots/Drone.glb");
        assert_eq!(
            index.entries_of_kind(AssetKind::Texture),
            vec!["Textures/Metal/plate.png".to_string()]
        );
        assert!(index.contains("Models/Crate.glb"));
        assert!(!index.contains("Sources/Raw/Crate.blend"));

        let folders: Vec<_> = index
            .folders()
            .into_iter()
            .map(|folder| (folder.path, folder.depth))
            .collect();
        assert_eq!(
            folders,
            vec![
                (String::new(), 0),
                ("Models".to_string(), 1),
                ("Models/Robots".to_string(), 2),
                ("Scenes".to_string(), 1),
                ("Textures".to_string(), 1),
                ("Textures/Metal".to_string(), 2),
            ]
        );
        assert_eq!(
            index
                .files_for_view("Models", "")
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["Models/Crate.glb", "Models/Robots/Drone.glb"]
        );
        assert_eq!(index.files_for_view("", "DRONE").len(), 1);
        assert_eq!(index.files_for_view("Models/Robots", "").len(), 1);
    }

    #[test]
    fn scans_recursive_assets_and_invalidates_on_tree_or_mtime_change() {
        let root = temp_dir("scan");
        let assets = root.join("Assets");
        let storage = DirStorage::new(assets.clone());
        storage
            .write_bytes("Models/Nested/Drone.glb", b"model")
            .expect("write model");
        storage
            .write_bytes("Art/Env/plate.png", b"texture")
            .expect("write texture");
        storage
            .write_bytes("Sources/Raw/Drone.blend", b"source")
            .expect("write source");
        let manager = FileManager::new(
            Box::new(DesktopAssetSource::with_base_dir(assets.clone())),
            Box::new(DirStorage::new(root.clone())),
        );

        let mut index = ProjectAssetIndex::scan(&manager);
        assert_eq!(index.error(), None);
        assert_eq!(
            index
                .entries()
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["Art/Env/plate.png", "Models/Nested/Drone.glb"]
        );
        let initial_signature = index.signature().to_string();
        assert!(!index.refresh(&manager));
        assert_eq!(index.signature(), initial_signature);

        // Adding a nested asset changes the path signature.
        storage
            .write_bytes("Art/Env/Sky/cliff.dds", b"texture")
            .expect("write nested texture");
        assert!(index.refresh(&manager));
        assert_eq!(
            index
                .entries()
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Art/Env/Sky/cliff.dds",
                "Art/Env/plate.png",
                "Models/Nested/Drone.glb"
            ]
        );

        // A modified mtime invalidates the cached entry even when paths match.
        let changed_signature = index.signature().to_string();
        let modified_file = std::fs::OpenOptions::new()
            .write(true)
            .open(assets.join("Art/Env/plate.png"))
            .expect("open texture");
        modified_file
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(90))
            .expect("bump mtime");
        drop(modified_file);
        assert!(index.refresh(&manager));
        assert_ne!(index.signature(), changed_signature);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn refresh_if_stale_uses_interval_and_manual_refresh_bypasses_it() {
        let root = temp_dir("stale");
        let assets = root.join("Assets");
        let storage = DirStorage::new(assets.clone());
        storage
            .write_bytes("Models/Crate.glb", b"model")
            .expect("write model");
        let manager = FileManager::new(
            Box::new(DesktopAssetSource::with_base_dir(assets)),
            Box::new(DirStorage::new(root.clone())),
        );
        let mut index = ProjectAssetIndex::scan(&manager);
        let checked = index.last_checked().expect("checked time");
        storage
            .write_bytes("Models/New.glb", b"model")
            .expect("write model");
        assert!(!index.refresh_if_stale(&manager, checked, Duration::from_secs(2)));
        assert!(!index.contains("Models/New.glb"));
        assert!(index.refresh_if_stale(
            &manager,
            checked + Duration::from_secs(3),
            Duration::from_secs(2)
        ));
        assert!(index.contains("Models/New.glb"));
        assert!(!index.refresh(&manager));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explorer_uses_logical_catalog_paths_not_manifest_urls() {
        let manifest = r#"{
            "format_version": 1,
            "build_id": "web-1",
            "assets": [
                {
                    "logical_path": "Props/Robot.glb",
                    "url": "https://cdn.example/assets/Props/Robot.glb",
                    "size": 44,
                    "content_hash": "sha256:abc",
                    "kind": "model"
                },
                {
                    "logical_path": "Art/Env/plate.png",
                    "url": "assets/Art/Env/plate.png"
                }
            ]
        }"#;
        let catalog = AssetCatalog::from_manifest_json(manifest).expect("manifest catalog");
        let index = ProjectAssetIndex::from_catalog(catalog);
        assert_eq!(index.catalog().build_id(), Some("web-1"));
        assert_eq!(
            index
                .catalog()
                .entry("Props/Robot.glb")
                .unwrap()
                .url
                .as_deref(),
            Some("https://cdn.example/assets/Props/Robot.glb")
        );
        assert_eq!(
            index
                .entries()
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["Art/Env/plate.png", "Props/Robot.glb"]
        );
        assert!(index.contains("Props/Robot.glb"));
        assert!(!index.contains("https://cdn.example/assets/Props/Robot.glb"));
        let items = index.items_for_view("", "robot");
        assert_eq!(items[0].path(), "Props/Robot.glb");
        assert_eq!(items[0].kind(), Some(AssetKind::Model));
    }

    #[test]
    fn explorer_rejects_case_colliding_catalog_paths() {
        let manifest = r#"{
            "format_version": 1,
            "assets": [
                {"logical_path": "Props/Robot.glb"},
                {"logical_path": "props/robot.glb"}
            ]
        }"#;
        assert!(AssetCatalog::from_manifest_json(manifest).is_err());
        let index = ProjectAssetIndex::from_paths(vec![
            "Props/Robot.glb".to_string(),
            "props/robot.glb".to_string(),
        ]);
        assert!(index.error().is_some());
        assert!(index.entries().is_empty());
    }

    #[test]
    fn file_operations_create_rename_move_and_delete_on_mutable_backends() {
        let root = temp_dir("file_ops");
        let assets = root.join("Assets");
        let storage = DirStorage::new(assets.clone());
        storage
            .write_bytes("Models/Crate.glb", b"model")
            .expect("write model");
        let manager = FileManager::new(
            Box::new(DesktopAssetSource::with_base_dir(assets.clone())),
            Box::new(DirStorage::new(root.clone())),
        );
        assert!(manager.asset_mutations_supported());
        assert_eq!(
            create_asset_folder(&manager, "", "Characters").unwrap(),
            "Characters"
        );
        assert!(create_asset_folder(&manager, "", "Characters").is_err());
        assert!(create_asset_folder(&manager, "", "../escape").is_err());
        let index = ProjectAssetIndex::scan(&manager);
        assert!(index.path_exists("Characters"));
        assert!(
            index
                .items_for_view("", "")
                .iter()
                .any(|item| { item.is_folder() && item.path() == "Characters" })
        );
        assert_eq!(
            move_asset_path(&manager, "Characters", "Models").unwrap(),
            "Models/Characters"
        );
        assert!(manager.asset_exists("Models/Characters"));
        assert_eq!(
            rename_asset_path(&manager, "Models/Crate.glb", "Box.glb").unwrap(),
            "Models/Box.glb"
        );
        assert!(rename_asset_path(&manager, "Models/Box.glb", "Box.glb").is_err());
        assert!(manager.asset_exists("Models/Box.glb"));
        assert_eq!(
            move_asset_path(&manager, "Models/Box.glb", "Characters").unwrap(),
            "Characters/Box.glb"
        );
        assert!(manager.asset_exists("Characters/Box.glb"));
        assert!(manager.asset_exists("Models/Characters"));
        assert!(move_asset_path(&manager, "Characters/Box.glb", "Characters").is_err());
        assert_eq!(
            copy_asset_path(&manager, "Characters/Box.glb", "Models").unwrap(),
            "Models/Box.glb"
        );
        assert!(manager.asset_exists("Models/Box.glb"));
        assert!(manager.asset_exists("Characters/Box.glb"));
        assert!(copy_asset_path(&manager, "Characters/Box.glb", "Models").is_err());
        assert!(copy_asset_path(&manager, "Characters", "Models").is_err());
        assert_eq!(
            copy_asset_path(&manager, "Characters", "Archive").unwrap(),
            "Archive/Characters"
        );
        assert!(manager.asset_exists("Archive/Characters/Box.glb"));
        delete_asset_path(&manager, "Characters").unwrap();
        assert!(!manager.asset_exists("Characters"));
        assert!(delete_asset_path(&manager, "").is_err());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resolves_only_supported_drop_pairs() {
        assert_eq!(
            resolve_drop(AssetKind::Model, DropTargetKind::Viewport),
            DropAction::ImportModel
        );
        assert_eq!(
            resolve_drop(
                AssetKind::Texture,
                DropTargetKind::MaterialChannel {
                    channel: "roughness".into()
                }
            ),
            DropAction::AssignTexture {
                channel: "roughness".into()
            }
        );
        assert_eq!(
            resolve_drop(AssetKind::Texture, DropTargetKind::MaterialPreview),
            DropAction::AssignTexture {
                channel: "base_color".into()
            }
        );
        assert!(matches!(
            resolve_drop(AssetKind::Model, DropTargetKind::MaterialPreview),
            DropAction::Rejected(_)
        ));
        assert!(matches!(
            resolve_drop(
                AssetKind::Texture,
                DropTargetKind::MaterialChannel {
                    channel: "alpha".into()
                }
            ),
            DropAction::Rejected(_)
        ));
        assert_eq!(
            resolve_drop(AssetKind::UiDocument, DropTargetKind::Viewport),
            DropAction::AddSceneLayer
        );
        assert_eq!(
            resolve_drop(AssetKind::Scene, DropTargetKind::Viewport),
            DropAction::AddSceneLayer
        );
        assert!(matches!(
            resolve_drop(AssetKind::Audio, DropTargetKind::Viewport),
            DropAction::Rejected(_)
        ));
        assert!(matches!(
            resolve_drop(AssetKind::Texture, DropTargetKind::None),
            DropAction::Rejected(_)
        ));
    }
}
