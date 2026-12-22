//! Platform-agnostic runtime asset catalog.
//!
//! The catalog lists logical asset paths relative to the runtime `Assets/`
//! root, independent of how a backend stores or serves them. Desktop, mobile,
//! and future web backends can either scan their [`AssetSource`] or return a
//! prebuilt catalog from a build-generated manifest.

use std::collections::{BTreeSet, HashMap, HashSet, hash_map::DefaultHasher};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::{AssetSource, FsError};

/// Current manifest format version.
pub const ASSET_CATALOG_FORMAT_VERSION: u32 = 1;

/// Error produced while listing, validating, or parsing a runtime catalog.
#[derive(Debug)]
pub enum AssetCatalogError {
    /// The underlying asset backend failed while listing assets.
    Fs(FsError),
    /// An entry used a path outside the safe logical asset namespace.
    UnsafePath(String),
    /// The same logical path appeared more than once.
    DuplicatePath(String),
    /// Two paths differ only by letter case and would collide on case-insensitive
    /// hosts or web URLs.
    CaseCollision {
        /// First path in deterministic order.
        first: String,
        /// Colliding path.
        second: String,
    },
    /// A manifest used an unsupported format version.
    UnsupportedFormatVersion(u32),
    /// A manifest was malformed JSON or missed required fields.
    InvalidManifest(String),
    /// A manifest could not be serialized.
    SerializeManifest(String),
}

impl fmt::Display for AssetCatalogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fs(error) => write!(formatter, "asset listing failed: {error}"),
            Self::UnsafePath(path) => write!(formatter, "unsafe asset path '{path}'"),
            Self::DuplicatePath(path) => write!(formatter, "duplicate asset path '{path}'"),
            Self::CaseCollision { first, second } => {
                write!(
                    formatter,
                    "asset paths '{first}' and '{second}' differ only by case"
                )
            }
            Self::UnsupportedFormatVersion(version) => {
                write!(
                    formatter,
                    "unsupported asset catalog format version {version}"
                )
            }
            Self::InvalidManifest(error) => write!(formatter, "invalid asset manifest: {error}"),
            Self::SerializeManifest(error) => {
                write!(formatter, "could not serialize asset manifest: {error}")
            }
        }
    }
}

impl std::error::Error for AssetCatalogError {}

impl From<FsError> for AssetCatalogError {
    fn from(error: FsError) -> Self {
        Self::Fs(error)
    }
}

/// One asset in a runtime catalog.
///
/// Logical paths are always forward-slash paths relative to the asset root,
/// without an `Assets/` prefix. `url` is an optional physical URL or storage
/// location used by fetch/preload backends; gameplay, documents, drag payloads,
/// and saves must keep using [`Self::logical_path`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetCatalogEntry {
    /// Forward-slash logical path relative to `Assets/`.
    pub logical_path: String,
    /// Optional physical storage location or URL for fetch/preload backends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional byte size supplied by the backend or build manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Optional deterministic content hash supplied by the backend or manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// Optional backend/build type metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Optional last modification time; mobile and static web backends may
    /// report `None`.
    #[serde(skip)]
    pub modified: Option<SystemTime>,
}

impl AssetCatalogEntry {
    /// Creates a catalog entry with only a logical path.
    pub fn new(logical_path: impl Into<String>) -> Self {
        Self {
            logical_path: logical_path.into(),
            url: None,
            size: None,
            content_hash: None,
            kind: None,
            modified: None,
        }
    }
}

/// Platform capability flags for the catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetCatalogCapabilities {
    /// Whether the backend can mutate runtime assets. Explorer mutations must
    /// stay disabled when this is false; static web builds are read-only.
    #[serde(default)]
    pub can_mutate: bool,
    /// Whether directory listing was produced by a live backend rather than a
    /// prebuilt manifest.
    #[serde(default)]
    pub has_directory_listing: bool,
}

/// Serializable JSON manifest for a prebuilt runtime asset catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetCatalogManifest {
    /// Manifest format version; see [`ASSET_CATALOG_FORMAT_VERSION`].
    pub format_version: u32,
    /// Optional build identifier for detecting stale preloaded builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    /// Runtime assets in deterministic logical-path order.
    #[serde(default)]
    pub assets: Vec<AssetCatalogEntry>,
    /// Runtime subdirectories in deterministic logical-path order. Empty
    /// directories are listed here so mutable backends can expose newly
    /// created folders before files are moved into them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
}

/// Platform-agnostic runtime asset catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetCatalog {
    format_version: u32,
    build_id: Option<String>,
    entries: Vec<AssetCatalogEntry>,
    folders: Vec<String>,
    capabilities: AssetCatalogCapabilities,
}

impl Default for AssetCatalog {
    fn default() -> Self {
        Self {
            format_version: ASSET_CATALOG_FORMAT_VERSION,
            build_id: None,
            entries: Vec::new(),
            folders: Vec::new(),
            capabilities: AssetCatalogCapabilities::default(),
        }
    }
}

impl AssetCatalog {
    /// Builds and validates a catalog from entries.
    pub fn from_entries(
        entries: impl IntoIterator<Item = AssetCatalogEntry>,
        build_id: Option<String>,
        capabilities: AssetCatalogCapabilities,
    ) -> Result<Self, AssetCatalogError> {
        Self::from_entries_with_folders(entries, Vec::new(), build_id, capabilities)
    }

    /// Builds and validates a catalog from entries and explicit subdirectories.
    pub fn from_entries_with_folders(
        entries: impl IntoIterator<Item = AssetCatalogEntry>,
        folders: impl IntoIterator<Item = String>,
        build_id: Option<String>,
        capabilities: AssetCatalogCapabilities,
    ) -> Result<Self, AssetCatalogError> {
        let entries = validate_entries(entries)?;
        let folders = validate_folders(folders, &entries)?;
        Ok(Self {
            format_version: ASSET_CATALOG_FORMAT_VERSION,
            build_id,
            entries,
            folders,
            capabilities,
        })
    }

    /// Builds a catalog containing logical paths with no optional metadata.
    pub fn from_logical_paths<I>(paths: I) -> Result<Self, AssetCatalogError>
    where
        I: IntoIterator<Item = String>,
    {
        Self::from_entries(
            paths.into_iter().map(AssetCatalogEntry::new),
            None,
            AssetCatalogCapabilities::default(),
        )
    }

    /// Scans an [`AssetSource`] into a validated catalog.
    ///
    /// `Sources/` is excluded because it is authoring-only. Backends that
    /// cannot report modification times simply produce entries with
    /// `modified: None`.
    pub fn from_source(source: &dyn AssetSource) -> Result<Self, AssetCatalogError> {
        let paths = source.list_dir("")?;
        let mut entries = Vec::new();
        for path in paths {
            let Some(logical_path) = normalize_catalog_path(&path)? else {
                continue;
            };
            let mut entry = AssetCatalogEntry::new(logical_path.clone());
            entry.modified = source.modified(&logical_path);
            entries.push(entry);
        }
        let folders = source.list_dirs("")?;
        Self::from_entries_with_folders(
            entries,
            folders,
            None,
            AssetCatalogCapabilities {
                can_mutate: source.can_mutate(),
                has_directory_listing: true,
            },
        )
    }

    /// Parses a build-generated JSON manifest.
    pub fn from_manifest_json(source: &str) -> Result<Self, AssetCatalogError> {
        let manifest: AssetCatalogManifest = serde_json::from_str(source)
            .map_err(|error| AssetCatalogError::InvalidManifest(error.to_string()))?;
        if manifest.format_version != ASSET_CATALOG_FORMAT_VERSION {
            return Err(AssetCatalogError::UnsupportedFormatVersion(
                manifest.format_version,
            ));
        }
        let entries = validate_entries(manifest.assets)?;
        let folders = validate_folders(manifest.folders, &entries)?;
        Ok(Self {
            format_version: manifest.format_version,
            build_id: manifest.build_id,
            entries,
            folders,
            capabilities: AssetCatalogCapabilities {
                can_mutate: false,
                has_directory_listing: false,
            },
        })
    }

    /// Serializes this catalog as a deterministic JSON manifest.
    pub fn to_manifest_json(&self) -> Result<String, AssetCatalogError> {
        let manifest = AssetCatalogManifest {
            format_version: self.format_version,
            build_id: self.build_id.clone(),
            assets: self.entries.clone(),
            folders: self.folders.clone(),
        };
        let mut source = serde_json::to_string_pretty(&manifest)
            .map_err(|error| AssetCatalogError::SerializeManifest(error.to_string()))?;
        source.push('\n');
        Ok(source)
    }

    /// Catalog format version.
    pub fn format_version(&self) -> u32 {
        self.format_version
    }

    /// Optional build identifier from a manifest.
    pub fn build_id(&self) -> Option<&str> {
        self.build_id.as_deref()
    }

    /// Backend capability flags.
    pub fn capabilities(&self) -> AssetCatalogCapabilities {
        self.capabilities
    }

    /// Whether the backend allows mutating runtime assets.
    pub fn can_mutate(&self) -> bool {
        self.capabilities.can_mutate
    }

    /// All entries in deterministic logical-path order.
    pub fn entries(&self) -> &[AssetCatalogEntry] {
        &self.entries
    }

    /// Looks up an entry by exact logical path.
    pub fn entry(&self, logical_path: &str) -> Option<&AssetCatalogEntry> {
        let path = safe_lookup_path(logical_path)?;
        self.entries
            .binary_search_by(|entry| entry.logical_path.as_str().cmp(path.as_str()))
            .ok()
            .map(|index| &self.entries[index])
    }

    /// Whether a logical asset path exists in the catalog.
    pub fn exists(&self, logical_path: &str) -> bool {
        self.entry(logical_path).is_some()
    }

    /// Explicit runtime subdirectories in deterministic logical-path order.
    ///
    /// Directory parents are included by the validator, so nested folders are
    /// present even when they contain no files yet.
    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// Returns every entry under `dir`, recursively, in deterministic order.
    ///
    /// An empty `dir` returns the whole catalog. Paths in the result remain
    /// relative to the asset root.
    pub fn list_dir(&self, dir: &str) -> Vec<&AssetCatalogEntry> {
        let folder = dir.replace('\\', "/").trim_matches('/').trim().to_string();
        if folder.is_empty() {
            return self.entries.iter().collect();
        }
        let prefix = format!("{folder}/");
        self.entries
            .iter()
            .filter(|entry| entry.logical_path.starts_with(&prefix))
            .collect()
    }

    /// Deterministic signature covering paths, optional metadata, build ID,
    /// and available modification times.
    ///
    /// Backends with `modified: None` still change signature when the catalog
    /// paths or manifest metadata change.
    pub fn signature(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.format_version.hash(&mut hasher);
        self.build_id.hash(&mut hasher);
        self.capabilities.can_mutate.hash(&mut hasher);
        self.capabilities.has_directory_listing.hash(&mut hasher);
        for folder in &self.folders {
            folder.hash(&mut hasher);
        }
        for entry in &self.entries {
            entry.logical_path.hash(&mut hasher);
            entry.url.hash(&mut hasher);
            entry.size.hash(&mut hasher);
            entry.content_hash.hash(&mut hasher);
            entry.kind.hash(&mut hasher);
            match entry.modified {
                Some(modified) => {
                    1_u8.hash(&mut hasher);
                    match modified.duration_since(std::time::UNIX_EPOCH) {
                        Ok(duration) => duration.as_nanos().hash(&mut hasher),
                        Err(error) => error.duration().as_nanos().hash(&mut hasher),
                    }
                }
                None => 0_u8.hash(&mut hasher),
            }
        }
        format!("{:016x}", hasher.finish())
    }
}

fn validate_entries(
    entries: impl IntoIterator<Item = AssetCatalogEntry>,
) -> Result<Vec<AssetCatalogEntry>, AssetCatalogError> {
    let mut normalized = Vec::new();
    for mut entry in entries {
        let Some(logical_path) = normalize_catalog_path(&entry.logical_path)? else {
            continue;
        };
        entry.logical_path = logical_path;
        normalized.push(entry);
    }
    normalized.sort_by(|left, right| left.logical_path.cmp(&right.logical_path));
    let mut exact = HashSet::new();
    let mut folded = HashMap::new();
    for entry in &normalized {
        if !exact.insert(entry.logical_path.clone()) {
            return Err(AssetCatalogError::DuplicatePath(entry.logical_path.clone()));
        }
        let key = entry.logical_path.to_lowercase();
        if let Some(first) = folded.insert(key, entry.logical_path.clone())
            && first != entry.logical_path
        {
            return Err(AssetCatalogError::CaseCollision {
                first,
                second: entry.logical_path.clone(),
            });
        }
    }
    Ok(normalized)
}

fn validate_folders(
    folders: impl IntoIterator<Item = String>,
    entries: &[AssetCatalogEntry],
) -> Result<Vec<String>, AssetCatalogError> {
    let mut normalized = BTreeSet::new();
    let mut add_with_parents = |path: &str| -> Result<(), AssetCatalogError> {
        let Some(path) = normalize_catalog_path(path)? else {
            return Ok(());
        };
        let mut current = String::new();
        for segment in path.split('/') {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(segment);
            normalized.insert(current.clone());
        }
        Ok(())
    };
    for folder in folders {
        add_with_parents(&folder)?;
    }
    for entry in entries {
        if let Some((parent, _)) = entry.logical_path.rsplit_once('/') {
            add_with_parents(parent)?;
        }
    }
    Ok(normalized.into_iter().collect())
}

fn safe_lookup_path(raw: &str) -> Option<String> {
    normalize_catalog_path(raw).unwrap_or_default()
}

/// Validates and normalizes a logical asset path.
///
/// Returns `Ok(None)` for the authoring-only top-level `Sources/` tree.
fn normalize_catalog_path(raw: &str) -> Result<Option<String>, AssetCatalogError> {
    if raw.is_empty() || raw != raw.trim() {
        return Err(AssetCatalogError::UnsafePath(raw.to_string()));
    }
    if raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return Err(AssetCatalogError::UnsafePath(raw.to_string()));
    }
    let mut segments = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains(':')
            || segment.contains('\0')
        {
            return Err(AssetCatalogError::UnsafePath(raw.to_string()));
        }
        segments.push(segment);
    }
    if segments
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case("Sources"))
    {
        return Ok(None);
    }
    Ok(Some(segments.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_paths_duplicates_and_case_collisions() {
        assert!(matches!(
            AssetCatalog::from_logical_paths(vec!["../secret.txt".to_string()]),
            Err(AssetCatalogError::UnsafePath(_))
        ));
        assert!(matches!(
            AssetCatalog::from_logical_paths(vec!["/absolute.png".to_string()]),
            Err(AssetCatalogError::UnsafePath(_))
        ));
        assert!(matches!(
            AssetCatalog::from_logical_paths(vec!["Art\\bad.png".to_string()]),
            Err(AssetCatalogError::UnsafePath(_))
        ));
        assert!(matches!(
            AssetCatalog::from_logical_paths(vec![
                "Models/Crate.glb".to_string(),
                "Models/Crate.glb".to_string(),
            ]),
            Err(AssetCatalogError::DuplicatePath(_))
        ));
        assert!(matches!(
            AssetCatalog::from_logical_paths(vec![
                "Models/Crate.glb".to_string(),
                "models/crate.glb".to_string(),
            ]),
            Err(AssetCatalogError::CaseCollision { .. })
        ));
    }

    #[test]
    fn excludes_sources_and_is_case_sensitive_for_lookup() {
        let catalog = AssetCatalog::from_logical_paths(vec![
            "Sources/Raw/Crate.blend".to_string(),
            "sources/other.fbx".to_string(),
            "Props/Robot.glb".to_string(),
        ])
        .expect("catalog");
        assert_eq!(catalog.entries().len(), 1);
        assert_eq!(catalog.entries()[0].logical_path, "Props/Robot.glb");
        assert!(catalog.exists("Props/Robot.glb"));
        assert!(!catalog.exists("props/robot.glb"));
        assert!(!catalog.exists("Sources/Raw/Crate.blend"));
    }

    #[test]
    fn manifest_round_trips_and_keeps_logical_paths_separate_from_urls() {
        let manifest = r#"{
            "format_version": 1,
            "build_id": "build-7",
            "assets": [
                {
                    "logical_path": "Art/Textures/plate.png",
                    "url": "https://cdn.example/assets/Art/Textures/plate.png",
                    "size": 1234,
                    "content_hash": "sha256:abc",
                    "kind": "texture"
                },
                {
                    "logical_path": "Props/Robot.glb",
                    "url": "assets/Props/Robot.glb",
                    "size": 99,
                    "content_hash": "sha256:def",
                    "kind": "model"
                }
            ]
        }"#;
        let catalog = AssetCatalog::from_manifest_json(manifest).expect("manifest");
        assert_eq!(catalog.format_version(), ASSET_CATALOG_FORMAT_VERSION);
        assert_eq!(catalog.build_id(), Some("build-7"));
        assert!(!catalog.can_mutate());
        assert!(!catalog.capabilities().has_directory_listing);
        assert!(catalog.entries()[0].modified.is_none());
        let robot = catalog.entry("Props/Robot.glb").expect("robot");
        assert_eq!(robot.logical_path, "Props/Robot.glb");
        assert_eq!(robot.url.as_deref(), Some("assets/Props/Robot.glb"));
        assert_eq!(robot.size, Some(99));
        assert_eq!(robot.content_hash.as_deref(), Some("sha256:def"));
        assert_eq!(robot.kind.as_deref(), Some("model"));
        assert!(!catalog.exists("assets/Props/Robot.glb"));
        assert_eq!(
            catalog
                .list_dir("Art")
                .iter()
                .map(|entry| entry.logical_path.as_str())
                .collect::<Vec<_>>(),
            vec!["Art/Textures/plate.png"]
        );

        let serialized = catalog.to_manifest_json().expect("serialize");
        assert_eq!(
            serialized,
            catalog.to_manifest_json().expect("deterministic"),
            "manifest output stays deterministic"
        );
        let restored = AssetCatalog::from_manifest_json(&serialized).expect("round trip");
        assert_eq!(restored, catalog);
        assert_eq!(restored.signature(), catalog.signature());
    }

    #[test]
    fn manifest_rejects_versions_and_paths_it_does_not_understand() {
        let wrong_version = r#"{"format_version": 99, "assets": []}"#;
        assert!(matches!(
            AssetCatalog::from_manifest_json(wrong_version),
            Err(AssetCatalogError::UnsupportedFormatVersion(99))
        ));
        let malformed = "{";
        assert!(matches!(
            AssetCatalog::from_manifest_json(malformed),
            Err(AssetCatalogError::InvalidManifest(_))
        ));
        let unsafe_manifest =
            r#"{"format_version": 1, "assets": [{"logical_path": "../escape.png"}]}"#;
        assert!(matches!(
            AssetCatalog::from_manifest_json(unsafe_manifest),
            Err(AssetCatalogError::UnsafePath(_))
        ));
    }
}
