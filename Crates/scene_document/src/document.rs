//! Unified versioned scene document envelope.
//!
//! A [`SceneDocument`] is one file format for 3D procedural scenes, 2D scenes,
//! and UI documents. It records an explicit [`SceneKind`], tagged
//! [`SceneContent`], and ordered [`SceneLayer`] references to other scene files
//! under the asset root.
//!
//! ```
//! use ignit_procgeo::scene::SceneBuilder;
//! use ignit_scene_document::{SceneDocument, SceneLayer};
//! use ignit_serialization::DocumentFormat;
//!
//! let document = SceneDocument::scene_3d(SceneBuilder::new()).with_layers(vec![
//!     SceneLayer::new("lighting", "Scenes/lighting.ron").with_label("Lighting"),
//! ]);
//! let source = document.to_source(DocumentFormat::Ron).unwrap();
//! let parsed = SceneDocument::from_source(&source, DocumentFormat::Ron).unwrap();
//! assert_eq!(parsed.layer_count(), 1);
//! assert_eq!(parsed.layers[0].path, "Scenes/lighting.ron");
//! ```

use std::fmt;
use std::path::Path;

use ignit_2d::document::Scene2D;
use ignit_file_manager::{FileManager, FsError};
use ignit_procgeo::scene::SceneBuilder;
use ignit_serialization::DocumentFormat;
use ignit_ui::UiDocument;
use serde::{Deserialize, Serialize};

/// Current unified scene document format version.
pub const SCENE_DOCUMENT_VERSION: u32 = 1;

/// Error produced while parsing, validating, loading, saving, or resolving a
/// scene document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneDocumentError {
    /// The source text did not parse as a unified or legacy document.
    Parse {
        /// Format name reported by [`DocumentFormat::name`].
        format: &'static str,
        /// Underlying parser error message.
        message: String,
    },
    /// A document could not be serialized.
    Serialize {
        /// Format name reported by [`DocumentFormat::name`].
        format: &'static str,
        /// Underlying serializer error message.
        message: String,
    },
    /// A document declared a format version newer than supported (or zero).
    UnsupportedVersion {
        /// Version found in the document.
        version: u32,
    },
    /// The explicit `kind` and tagged `content` disagree.
    KindMismatch {
        /// Value of the `kind` field.
        kind: SceneKind,
        /// Kind implied by the `content` variant.
        content: SceneKind,
    },
    /// The parsed document failed content validation.
    InvalidDocument {
        /// Validation error message.
        message: String,
    },
    /// A layer references a scene file that could not be found.
    MissingScene {
        /// Missing asset-root logical path.
        path: String,
        /// Scene file that declared the reference, when resolved from a layer.
        referenced_by: Option<String>,
        /// Layer ID that declared the reference.
        layer_id: Option<String>,
    },
    /// A layer entry is malformed.
    InvalidLayer {
        /// Index of the layer in its document.
        layer_index: usize,
        /// Layer ID when available.
        layer_id: Option<String>,
        /// Validation error message.
        message: String,
    },
    /// Two layers in the same document use the same ID.
    DuplicateLayerId {
        /// Duplicated layer ID.
        id: String,
    },
    /// A layer path is not a safe asset-root logical path.
    InvalidLayerPath {
        /// Layer ID when available.
        layer_id: Option<String>,
        /// Rejected path.
        path: String,
        /// Why the path was rejected.
        reason: String,
    },
    /// A layer directly references the document that declares it.
    SelfReference {
        /// Referenced path.
        path: String,
    },
    /// Layer references form a cycle.
    LayerCycle {
        /// Paths from the first repeated scene through the complete cycle.
        chain: Vec<String>,
    },
    /// Reading a scene source failed.
    Read {
        /// Path that could not be read.
        path: String,
        /// Underlying I/O or asset error.
        message: String,
    },
    /// Saving a scene document failed.
    Io {
        /// Destination path.
        path: String,
        /// Underlying I/O error.
        message: String,
    },
}

impl fmt::Display for SceneDocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse { format, message } => {
                write!(
                    formatter,
                    "scene document ({format}) parse error: {message}"
                )
            }
            Self::Serialize { format, message } => {
                write!(
                    formatter,
                    "scene document ({format}) serialization error: {message}"
                )
            }
            Self::UnsupportedVersion { version } => write!(
                formatter,
                "unsupported scene document version {version} (max {SCENE_DOCUMENT_VERSION})"
            ),
            Self::KindMismatch { kind, content } => write!(
                formatter,
                "scene document kind {kind:?} does not match content tag {content:?}"
            ),
            Self::InvalidDocument { message } => {
                write!(formatter, "invalid scene document: {message}")
            }
            Self::MissingScene {
                path,
                referenced_by,
                layer_id,
            } => match (referenced_by, layer_id) {
                (Some(referenced_by), Some(layer_id)) => write!(
                    formatter,
                    "scene '{referenced_by}' layer '{layer_id}' references missing scene '{path}'"
                ),
                _ => write!(formatter, "missing scene document '{path}'"),
            },
            Self::InvalidLayer {
                layer_index,
                layer_id,
                message,
            } => match layer_id {
                Some(layer_id) => {
                    write!(
                        formatter,
                        "invalid scene layer {layer_index} ('{layer_id}'): {message}"
                    )
                }
                None => write!(formatter, "invalid scene layer {layer_index}: {message}"),
            },
            Self::DuplicateLayerId { id } => write!(formatter, "duplicate scene layer ID '{id}'"),
            Self::InvalidLayerPath {
                layer_id,
                path,
                reason,
            } => match layer_id {
                Some(layer_id) => {
                    write!(
                        formatter,
                        "invalid path '{path}' in scene layer '{layer_id}': {reason}"
                    )
                }
                None => write!(formatter, "invalid scene layer path '{path}': {reason}"),
            },
            Self::SelfReference { path } => {
                write!(
                    formatter,
                    "scene '{path}' cannot reference itself as a layer"
                )
            }
            Self::LayerCycle { chain } => {
                write!(formatter, "scene layer cycle: {}", chain.join(" -> "))
            }
            Self::Read { path, message } => write!(formatter, "failed to read '{path}': {message}"),
            Self::Io { path, message } => write!(formatter, "failed to save '{path}': {message}"),
        }
    }
}

impl std::error::Error for SceneDocumentError {}

/// Kind of scene content stored in a [`SceneDocument`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SceneKind {
    /// 3D procedural scene (`ignit_procgeo::scene::SceneBuilder`).
    Scene3D,
    /// 2D scene (`ignit_2d::document::Scene2D`).
    Scene2D,
    /// Retained UI document (`ignit_ui::UiDocument`).
    Ui,
}

impl fmt::Display for SceneKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scene3D => formatter.write_str("Scene3D"),
            Self::Scene2D => formatter.write_str("Scene2D"),
            Self::Ui => formatter.write_str("Ui"),
        }
    }
}

/// Tagged payload of a [`SceneDocument`].
///
/// The variant tag is the explicit content tag; the envelope's `kind` field
/// must match it. Construct documents with [`SceneDocument::scene_3d`],
/// [`SceneDocument::scene_2d`], or [`SceneDocument::ui`] to keep both in sync.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SceneContent {
    /// 3D procedural scene content.
    Scene3D(Box<SceneBuilder>),
    /// 2D scene content.
    Scene2D(Box<Scene2D>),
    /// UI document content.
    Ui(Box<UiDocument>),
}

impl SceneContent {
    /// Returns the [`SceneKind`] corresponding to this content variant.
    pub fn kind(&self) -> SceneKind {
        match self {
            Self::Scene3D(_) => SceneKind::Scene3D,
            Self::Scene2D(_) => SceneKind::Scene2D,
            Self::Ui(_) => SceneKind::Ui,
        }
    }

    /// Borrows the 3D scene content, if this is a 3D document.
    pub fn as_scene_3d(&self) -> Option<&SceneBuilder> {
        match self {
            Self::Scene3D(scene) => Some(scene),
            _ => None,
        }
    }

    /// Mutably borrows the 3D scene content, if this is a 3D document.
    pub fn as_scene_3d_mut(&mut self) -> Option<&mut SceneBuilder> {
        match self {
            Self::Scene3D(scene) => Some(scene),
            _ => None,
        }
    }

    /// Borrows the 2D scene content, if this is a 2D document.
    pub fn as_scene_2d(&self) -> Option<&Scene2D> {
        match self {
            Self::Scene2D(scene) => Some(scene),
            _ => None,
        }
    }

    /// Mutably borrows the 2D scene content, if this is a 2D document.
    pub fn as_scene_2d_mut(&mut self) -> Option<&mut Scene2D> {
        match self {
            Self::Scene2D(scene) => Some(scene),
            _ => None,
        }
    }

    /// Borrows the UI document content, if this is a UI document.
    pub fn as_ui(&self) -> Option<&UiDocument> {
        match self {
            Self::Ui(document) => Some(document),
            _ => None,
        }
    }

    /// Mutably borrows the UI document content, if this is a UI document.
    pub fn as_ui_mut(&mut self) -> Option<&mut UiDocument> {
        match self {
            Self::Ui(document) => Some(document),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), SceneDocumentError> {
        match self {
            Self::Scene3D(_) => Ok(()),
            Self::Scene2D(scene) => scene
                .validate()
                .map_err(|message| SceneDocumentError::InvalidDocument { message }),
            Self::Ui(document) => document
                .validate()
                .map_err(|message| SceneDocumentError::InvalidDocument { message }),
        }
    }
}

/// One ordered layer reference to another scene document.
///
/// `path` is an asset-root logical path (forward slashes, relative to the
/// runtime `Assets/` root with no `Assets/` prefix), for example
/// `"Scenes/lighting.ron"`. Layers render in vector order; `visible` toggles a
/// layer without removing it from resolution and validation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLayer {
    /// Stable layer identity, unique within its parent document.
    pub id: String,
    /// Optional display label shown by editor outliners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Asset-root logical path of the referenced scene document.
    pub path: String,
    /// Whether the layer is rendered/active.
    #[serde(default = "default_layer_visible")]
    pub visible: bool,
}

fn default_layer_visible() -> bool {
    true
}

impl SceneLayer {
    /// Creates a visible layer with no label.
    pub fn new(id: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: None,
            path: path.into(),
            visible: true,
        }
    }

    /// Sets the display label.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets whether the layer is visible.
    pub fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Canonical unified scene document.
///
/// The `version`, `kind`, `content`, and `layers` fields serialize directly in
/// RON, JSON, TOML, and YAML through
/// [`ignit_serialization::DocumentFormat`]. Legacy `SceneBuilder` and
/// `UiDocument` sources are converted into this envelope on load.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneDocument {
    /// Unified scene format version. Current is [`SCENE_DOCUMENT_VERSION`].
    pub version: u32,
    /// Explicit content kind; must match the [`SceneContent`] variant.
    pub kind: SceneKind,
    /// Tagged scene payload.
    pub content: SceneContent,
    /// Ordered layer references to other scene documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<SceneLayer>,
}

#[derive(Deserialize)]
#[serde(rename = "UiDocument", deny_unknown_fields)]
#[allow(dead_code)]
struct LegacyUiProbe {
    #[serde(default = "default_legacy_ui_version")]
    version: u32,
    roots: serde::de::IgnoredAny,
}

fn default_legacy_ui_version() -> u32 {
    ignit_ui::UI_DOCUMENT_VERSION
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LegacyHint {
    Auto,
    Ui,
}

impl SceneDocument {
    /// Wraps a 3D procedural scene in a unified 3D document.
    pub fn scene_3d(scene: SceneBuilder) -> Self {
        Self {
            version: SCENE_DOCUMENT_VERSION,
            kind: SceneKind::Scene3D,
            content: SceneContent::Scene3D(Box::new(scene)),
            layers: Vec::new(),
        }
    }

    /// Wraps a 2D scene in a unified 2D document.
    pub fn scene_2d(scene: Scene2D) -> Self {
        Self {
            version: SCENE_DOCUMENT_VERSION,
            kind: SceneKind::Scene2D,
            content: SceneContent::Scene2D(Box::new(scene)),
            layers: Vec::new(),
        }
    }

    /// Wraps a UI document in a unified UI scene document.
    pub fn ui(document: UiDocument) -> Self {
        Self {
            version: SCENE_DOCUMENT_VERSION,
            kind: SceneKind::Ui,
            content: SceneContent::Ui(Box::new(document)),
            layers: Vec::new(),
        }
    }

    /// Replaces the ordered layer list.
    pub fn with_layers(mut self, layers: Vec<SceneLayer>) -> Self {
        self.layers = layers;
        self
    }

    /// Appends one layer reference at the end of the order.
    pub fn with_layer(mut self, layer: SceneLayer) -> Self {
        self.layers.push(layer);
        self
    }

    /// Returns the explicit document kind.
    pub fn kind(&self) -> SceneKind {
        self.kind
    }

    /// Returns the number of layer references.
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Borrows the 3D scene payload, if this is a 3D document.
    pub fn as_scene_3d(&self) -> Option<&SceneBuilder> {
        self.content.as_scene_3d()
    }

    /// Mutably borrows the 3D scene payload, if this is a 3D document.
    pub fn as_scene_3d_mut(&mut self) -> Option<&mut SceneBuilder> {
        self.content.as_scene_3d_mut()
    }

    /// Borrows the 2D scene payload, if this is a 2D document.
    pub fn as_scene_2d(&self) -> Option<&Scene2D> {
        self.content.as_scene_2d()
    }

    /// Mutably borrows the 2D scene payload, if this is a 2D document.
    pub fn as_scene_2d_mut(&mut self) -> Option<&mut Scene2D> {
        self.content.as_scene_2d_mut()
    }

    /// Borrows the UI document payload, if this is a UI document.
    pub fn as_ui(&self) -> Option<&UiDocument> {
        self.content.as_ui()
    }

    /// Mutably borrows the UI document payload, if this is a UI document.
    pub fn as_ui_mut(&mut self) -> Option<&mut UiDocument> {
        self.content.as_ui_mut()
    }

    /// Validates version, kind/content agreement, content, and layer metadata.
    pub fn validate(&self) -> Result<(), SceneDocumentError> {
        self.validate_version()?;
        if self.kind != self.content.kind() {
            return Err(SceneDocumentError::KindMismatch {
                kind: self.kind,
                content: self.content.kind(),
            });
        }
        self.content.validate()?;
        validate_scene_layers(&self.layers, None)
    }

    /// Validates the document and rejects direct self-references to
    /// `owner_path`.
    pub fn validate_with_path(&self, owner_path: &str) -> Result<(), SceneDocumentError> {
        self.validate()?;
        validate_scene_layers(&self.layers, Some(owner_path))
    }

    fn validate_version(&self) -> Result<(), SceneDocumentError> {
        if self.version == 0 || self.version > SCENE_DOCUMENT_VERSION {
            return Err(SceneDocumentError::UnsupportedVersion {
                version: self.version,
            });
        }
        Ok(())
    }

    /// Parses a unified scene document, falling back to legacy `SceneBuilder`
    /// and `UiDocument` sources.
    ///
    /// Legacy `SceneBuilder` files load as [`SceneKind::Scene3D`]. Legacy
    /// `UiDocument` files load as [`SceneKind::Ui`]. Both are normalized into
    /// the unified envelope and serialize back in the unified format.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, SceneDocumentError> {
        Self::from_source_with_hint(source, format, LegacyHint::Auto)
    }

    /// Parses a scene source with a path-derived legacy hint.
    ///
    /// Sources with a `.ui.` file-name segment are tried as legacy UI
    /// documents before other legacy fallbacks. Unified sources still parse as
    /// unified documents regardless of the path.
    pub fn from_source_for_path(
        source: &str,
        path: impl AsRef<Path>,
    ) -> Result<Self, SceneDocumentError> {
        let path = path.as_ref();
        let format = DocumentFormat::from_path(path);
        let hint = if is_legacy_ui_path(path) {
            LegacyHint::Ui
        } else {
            LegacyHint::Auto
        };
        Self::from_source_with_hint(source, format, hint)
    }

    fn from_source_with_hint(
        source: &str,
        format: DocumentFormat,
        hint: LegacyHint,
    ) -> Result<Self, SceneDocumentError> {
        match format.parse::<Self>(source) {
            Ok(document) => {
                document.validate()?;
                Ok(document)
            }
            Err(unified_error) => {
                if hint == LegacyHint::Ui
                    && let Some(result) = parse_legacy_ui(source, format)
                {
                    return result;
                }
                if let Ok(scene) = SceneBuilder::from_source(source, format) {
                    let document = Self::scene_3d(scene);
                    document.validate()?;
                    return Ok(document);
                }
                if hint != LegacyHint::Ui
                    && let Some(result) = parse_legacy_ui(source, format)
                {
                    return result;
                }
                let _ = unified_error;
                Err(SceneDocumentError::Parse {
                    format: format.name(),
                    message: unified_error,
                })
            }
        }
    }

    /// Serializes the document in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, SceneDocumentError> {
        format
            .serialize(self)
            .map_err(|message| SceneDocumentError::Serialize {
                format: format.name(),
                message,
            })
    }

    /// Serializes the document as pretty-printed canonical RON.
    pub fn to_ron(&self) -> Result<String, SceneDocumentError> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Parses a canonical RON scene document, with legacy fallback.
    pub fn from_ron(source: &str) -> Result<Self, SceneDocumentError> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Reads and parses a scene document from a filesystem path or the global
    /// asset file manager.
    ///
    /// The format is selected from the path extension. Legacy worlds or UI
    /// files are loaded transparently; subsequent saves write the unified
    /// format.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SceneDocumentError> {
        let path = path.as_ref();
        let path_text = path.to_string_lossy().into_owned();
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(fs_error) => match FileManager::global() {
                Ok(manager) => match manager.read_asset_to_string(&path_text) {
                    Ok(source) => source,
                    Err(FsError::NotFound(missing)) => {
                        return Err(SceneDocumentError::MissingScene {
                            path: missing,
                            referenced_by: None,
                            layer_id: None,
                        });
                    }
                    Err(error) => {
                        return Err(SceneDocumentError::Read {
                            path: path_text,
                            message: error.to_string(),
                        });
                    }
                },
                Err(error) => {
                    return Err(SceneDocumentError::Read {
                        path: path_text,
                        message: format!("{fs_error}; {error}"),
                    });
                }
            },
        };
        Self::from_source_for_path(&source, path)
    }

    /// Serializes the document as the unified scene format selected by the
    /// destination extension and writes it atomically.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), SceneDocumentError> {
        let path = path.as_ref();
        self.validate()?;
        let format = DocumentFormat::from_path(path);
        let source = self.to_source(format)?;
        ignit_editor::atomic_write(path, &source).map_err(|error| SceneDocumentError::Io {
            path: path.to_string_lossy().into_owned(),
            message: error.to_string(),
        })
    }
}

fn parse_legacy_ui(
    source: &str,
    format: DocumentFormat,
) -> Option<Result<SceneDocument, SceneDocumentError>> {
    if format.parse::<LegacyUiProbe>(source).is_err() {
        return None;
    }
    Some(
        UiDocument::from_source(source, format)
            .map(SceneDocument::ui)
            .map_err(|message| SceneDocumentError::Parse {
                format: format.name(),
                message,
            }),
    )
}

/// Returns `true` when a path carries the legacy `.ui.<format>` suffix.
pub fn is_legacy_ui_path(path: impl AsRef<Path>) -> bool {
    let name = path
        .as_ref()
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.contains(".ui.")
}

/// Validates layer IDs, paths, duplicates, and optional direct self-reference.
///
/// Cycle and missing-target checks require loading referenced files and are
/// performed by [`crate::resolve_scene_document`].
pub fn validate_scene_layers(
    layers: &[SceneLayer],
    owner_path: Option<&str>,
) -> Result<(), SceneDocumentError> {
    let mut ids = std::collections::HashSet::new();
    for (layer_index, layer) in layers.iter().enumerate() {
        if layer.id.trim().is_empty() {
            return Err(SceneDocumentError::InvalidLayer {
                layer_index,
                layer_id: None,
                message: "layer ID cannot be empty".to_string(),
            });
        }
        if layer.id != layer.id.trim() {
            return Err(SceneDocumentError::InvalidLayer {
                layer_index,
                layer_id: Some(layer.id.clone()),
                message: "layer ID cannot have surrounding whitespace".to_string(),
            });
        }
        if !ids.insert(layer.id.clone()) {
            return Err(SceneDocumentError::DuplicateLayerId {
                id: layer.id.clone(),
            });
        }
        validate_layer_path(&layer.id, &layer.path)?;
        if owner_path == Some(layer.path.as_str()) {
            return Err(SceneDocumentError::SelfReference {
                path: layer.path.clone(),
            });
        }
    }
    Ok(())
}

fn validate_layer_path(layer_id: &str, path: &str) -> Result<(), SceneDocumentError> {
    let reason = if path.is_empty() {
        Some("path is empty".to_string())
    } else if path != path.trim() {
        Some("path has surrounding whitespace".to_string())
    } else if path.starts_with('/') {
        Some("path must be relative to the asset root".to_string())
    } else if path.contains('\\') {
        Some("path must use forward slashes".to_string())
    } else if path.contains('\0') {
        Some("path contains a NUL character".to_string())
    } else if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        Some("path contains an empty or traversal segment".to_string())
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(SceneDocumentError::InvalidLayerPath {
            layer_id: Some(layer_id.to_string()),
            path: path.to_string(),
            reason,
        });
    }
    Ok(())
}
