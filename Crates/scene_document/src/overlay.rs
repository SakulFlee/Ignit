//! Sparse editor overlays for code-built scenes.
//!
//! A [`SceneOverlay`] records only additions, overrides, and removals relative
//! to a base [`SceneDocument`]. Items are addressed by
//! their stable IDs; omitted items are inherited from the base. Overrides
//! replace a complete item record rather than applying field-level patches.
//!
//! Overlay application is deterministic and shared by runtime loading and the
//! editor. Stale overrides for items that no longer exist in the base are
//! ignored with a diagnostic, while additions remain additions and removals
//! remain explicit tombstones.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use ignit_2d::document::{
    Scene2D, Scene2DCamera, Scene2DGroup, Scene2DPhysicsSettings, Scene2DShape,
};
use ignit_file_manager::{FileManager, FsError};
use ignit_procgeo::scene::{
    EntityDescriptor, SceneAudioSource, SceneAudioZone, SceneBuilder, SceneCamera,
    SceneEnvironment, SceneGroup, SceneLight, SceneMaterial, SceneModel, SceneParent,
};
use ignit_serialization::DocumentFormat;
use serde::{Deserialize, Serialize};

use crate::document::{SceneDocument, SceneKind};

/// Version of the overlay document format.
pub const SCENE_OVERLAY_VERSION: u32 = 1;

/// Error produced while parsing, applying, diffing, or saving an overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayError {
    /// The overlay kind does not match its content or target scene.
    KindMismatch {
        /// Expected scene kind.
        expected: SceneKind,
        /// Actual scene kind.
        found: SceneKind,
    },
    /// An addressable scene item has no stable ID and cannot be overlaid.
    MissingId {
        /// Item category, such as `entity` or `shape`.
        category: &'static str,
        /// Zero-based index in the collection.
        index: usize,
    },
    /// Two addressable items share an ID.
    DuplicateId {
        /// Item category.
        category: &'static str,
        /// Duplicated ID.
        id: String,
    },
    /// The document version is unsupported.
    UnsupportedVersion {
        /// Version found in the overlay.
        version: u32,
    },
    /// Parsing an overlay source failed.
    Parse {
        /// Format name.
        format: &'static str,
        /// Parser error.
        message: String,
    },
    /// Serializing an overlay failed.
    Serialize {
        /// Format name.
        format: &'static str,
        /// Serializer error.
        message: String,
    },
    /// Reading or writing an overlay failed.
    Io {
        /// Affected path.
        path: String,
        /// Underlying error.
        message: String,
    },
    /// Scene validation failed after applying an overlay.
    InvalidScene(String),
}

impl fmt::Display for OverlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KindMismatch { expected, found } => {
                write!(
                    f,
                    "overlay kind {expected} does not match scene kind {found}"
                )
            }
            Self::MissingId { category, index } => {
                write!(f, "{category} at index {index} has no stable ID")
            }
            Self::DuplicateId { category, id } => {
                write!(f, "duplicate {category} ID '{id}'")
            }
            Self::UnsupportedVersion { version } => write!(
                f,
                "unsupported scene overlay version {version} (max {SCENE_OVERLAY_VERSION})"
            ),
            Self::Parse { format, message } => {
                write!(f, "scene overlay ({format}) parse error: {message}")
            }
            Self::Serialize { format, message } => {
                write!(f, "scene overlay ({format}) serialization error: {message}")
            }
            Self::Io { path, message } => write!(f, "overlay I/O failed for '{path}': {message}"),
            Self::InvalidScene(message) => write!(f, "invalid scene after overlay: {message}"),
        }
    }
}

impl std::error::Error for OverlayError {}

/// One optional scene-level setting in an overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlaySetting<T> {
    /// Keep the base value.
    Inherit,
    /// Replace the base value, or create one when the base had none.
    Set(T),
    /// Remove the base value when present.
    Clear,
}

impl<T> Default for OverlaySetting<T> {
    fn default() -> Self {
        Self::Inherit
    }
}

impl<T> OverlaySetting<T> {
    /// Returns whether this setting inherits the base value.
    pub fn is_inherit(&self) -> bool {
        matches!(self, Self::Inherit)
    }
}

/// Sparse overlay for a 3D procedural scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene3DOverlay {
    /// Replacement records for existing entities.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_entities: Vec<EntityDescriptor>,
    /// New entity records not present in the base.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_entities: Vec<EntityDescriptor>,
    /// IDs of base entities to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_entities: Vec<String>,
    /// Replacement records for existing materials.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub override_materials: BTreeMap<String, SceneMaterial>,
    /// New materials.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub add_materials: BTreeMap<String, SceneMaterial>,
    /// Names of base materials to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_materials: Vec<String>,
    /// Replacement records for existing groups.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_groups: Vec<SceneGroup>,
    /// New groups.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_groups: Vec<SceneGroup>,
    /// IDs of base groups to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_groups: Vec<String>,
    /// Replacement records for existing models.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_models: Vec<SceneModel>,
    /// New models.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_models: Vec<SceneModel>,
    /// IDs of base models to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_models: Vec<String>,
    /// Replacement records for existing lights.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_lights: Vec<SceneLight>,
    /// New lights.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_lights: Vec<SceneLight>,
    /// IDs of base lights to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_lights: Vec<String>,
    /// Replacement records for existing audio sources.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_audio_sources: Vec<SceneAudioSource>,
    /// New audio sources.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_audio_sources: Vec<SceneAudioSource>,
    /// IDs of base audio sources to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_audio_sources: Vec<String>,
    /// Replacement records for existing audio zones.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_audio_zones: Vec<SceneAudioZone>,
    /// New audio zones.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_audio_zones: Vec<SceneAudioZone>,
    /// IDs of base audio zones to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_audio_zones: Vec<String>,
    /// Parent assignments that replace the base parent for a child.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<SceneParent>,
    /// Child IDs whose base parent is cleared.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unparent: Vec<String>,
    /// Scene camera override.
    #[serde(skip_serializing_if = "OverlaySetting::is_inherit")]
    pub camera: OverlaySetting<SceneCamera>,
    /// Scene environment override.
    #[serde(skip_serializing_if = "OverlaySetting::is_inherit")]
    pub environment: OverlaySetting<SceneEnvironment>,
}

/// Sparse overlay for a 2D scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DOverlay {
    /// Replacement records for existing shapes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_shapes: Vec<Scene2DShape>,
    /// New shapes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_shapes: Vec<Scene2DShape>,
    /// IDs of base shapes to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_shapes: Vec<String>,
    /// Replacement records for existing groups.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub override_groups: Vec<Scene2DGroup>,
    /// New groups.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub add_groups: Vec<Scene2DGroup>,
    /// IDs of base groups to remove.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_groups: Vec<String>,
    /// Parent assignments that replace the base parent for a child.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<ignit_2d::Scene2DParent>,
    /// Child IDs whose base parent is cleared.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unparent: Vec<String>,
    /// Camera override.
    #[serde(skip_serializing_if = "OverlaySetting::is_inherit")]
    pub camera: OverlaySetting<Scene2DCamera>,
    /// Physics settings override.
    #[serde(skip_serializing_if = "OverlaySetting::is_inherit")]
    pub physics: OverlaySetting<Scene2DPhysicsSettings>,
    /// Background color override.
    #[serde(skip_serializing_if = "OverlaySetting::is_inherit")]
    pub background: OverlaySetting<[f32; 4]>,
}

impl Scene3DOverlay {
    /// Returns whether the overlay changes nothing.
    pub fn is_empty(&self) -> bool {
        self.override_entities.is_empty()
            && self.add_entities.is_empty()
            && self.remove_entities.is_empty()
            && self.override_materials.is_empty()
            && self.add_materials.is_empty()
            && self.remove_materials.is_empty()
            && self.override_groups.is_empty()
            && self.add_groups.is_empty()
            && self.remove_groups.is_empty()
            && self.override_models.is_empty()
            && self.add_models.is_empty()
            && self.remove_models.is_empty()
            && self.override_lights.is_empty()
            && self.add_lights.is_empty()
            && self.remove_lights.is_empty()
            && self.override_audio_sources.is_empty()
            && self.add_audio_sources.is_empty()
            && self.remove_audio_sources.is_empty()
            && self.override_audio_zones.is_empty()
            && self.add_audio_zones.is_empty()
            && self.remove_audio_zones.is_empty()
            && self.parents.is_empty()
            && self.unparent.is_empty()
            && self.camera.is_inherit()
            && self.environment.is_inherit()
    }
}

impl Scene2DOverlay {
    /// Returns whether the overlay changes nothing.
    pub fn is_empty(&self) -> bool {
        self.override_shapes.is_empty()
            && self.add_shapes.is_empty()
            && self.remove_shapes.is_empty()
            && self.override_groups.is_empty()
            && self.add_groups.is_empty()
            && self.remove_groups.is_empty()
            && self.parents.is_empty()
            && self.unparent.is_empty()
            && self.camera.is_inherit()
            && self.physics.is_inherit()
            && self.background.is_inherit()
    }
}

/// Tagged sparse content of a scene overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SceneOverlayContent {
    /// 3D scene overlay.
    Scene3D(Box<Scene3DOverlay>),
    /// 2D scene overlay.
    Scene2D(Box<Scene2DOverlay>),
}

/// Versioned sparse overlay for a code-built scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneOverlay {
    /// Overlay format version.
    pub version: u32,
    /// Scene kind addressed by the overlay.
    pub kind: SceneKind,
    /// Sparse content.
    pub content: SceneOverlayContent,
}

/// Result of applying an overlay to a base scene.
#[derive(Clone, Debug)]
pub struct AppliedOverlay {
    /// Effective scene after applying all non-stale changes.
    pub document: SceneDocument,
    /// Non-fatal diagnostics, such as stale overrides or rejected references.
    pub diagnostics: Vec<String>,
}

/// A code-built base scene paired with an optional editor overlay path.
#[derive(Clone, Debug)]
pub struct SceneOverlaySource {
    base: SceneDocument,
    overlay_path: String,
}

impl SceneOverlaySource {
    /// Creates a source for a base document and logical overlay path.
    pub fn new(base: SceneDocument, overlay_path: impl Into<String>) -> Self {
        Self {
            base,
            overlay_path: overlay_path.into(),
        }
    }

    /// Borrows the code-built base scene.
    pub fn base(&self) -> &SceneDocument {
        &self.base
    }

    /// Logical asset path of the overlay file.
    pub fn overlay_path(&self) -> &str {
        &self.overlay_path
    }

    /// Resolves the effective scene by applying the overlay when the file
    /// exists, or returns the base unchanged when it does not.
    pub fn resolve(&self) -> Result<AppliedOverlay, OverlayError> {
        match SceneOverlay::load_optional(&self.overlay_path)? {
            Some(overlay) => overlay.apply(&self.base),
            None => Ok(AppliedOverlay {
                document: self.base.clone(),
                diagnostics: Vec::new(),
            }),
        }
    }
}

impl SceneOverlay {
    /// Creates an empty overlay for `kind`.
    pub fn empty(kind: SceneKind) -> Self {
        let content = match kind {
            SceneKind::Scene3D => SceneOverlayContent::Scene3D(Box::default()),
            SceneKind::Scene2D => SceneOverlayContent::Scene2D(Box::default()),
            SceneKind::Ui => SceneOverlayContent::Scene3D(Box::default()),
        };
        Self {
            version: SCENE_OVERLAY_VERSION,
            kind,
            content,
        }
    }

    /// Returns whether the overlay changes nothing.
    pub fn is_empty(&self) -> bool {
        match &self.content {
            SceneOverlayContent::Scene3D(content) => content.is_empty(),
            SceneOverlayContent::Scene2D(content) => content.is_empty(),
        }
    }

    /// Parses an overlay source in the given format.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, OverlayError> {
        let overlay: Self = format
            .parse(source)
            .map_err(|message| OverlayError::Parse {
                format: format.name(),
                message,
            })?;
        overlay.validate()?;
        Ok(overlay)
    }

    /// Loads an overlay from a file or the asset file manager.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, OverlayError> {
        let path = path.as_ref();
        let path_text = path.to_string_lossy().into_owned();
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(fs_error) => match FileManager::global() {
                Ok(manager) => match manager.read_asset_to_string(&path_text) {
                    Ok(source) => source,
                    Err(FsError::NotFound(_)) => {
                        return Err(OverlayError::Io {
                            path: path_text,
                            message: "file not found".to_string(),
                        });
                    }
                    Err(error) => {
                        return Err(OverlayError::Io {
                            path: path_text,
                            message: format!("{fs_error}; {error}"),
                        });
                    }
                },
                Err(error) => {
                    return Err(OverlayError::Io {
                        path: path_text,
                        message: format!("{fs_error}; {error}"),
                    });
                }
            },
        };
        Self::from_source(&source, DocumentFormat::from_path(path))
    }

    /// Loads an overlay file when it exists, returning `None` when missing.
    pub fn load_optional(path: impl AsRef<Path>) -> Result<Option<Self>, OverlayError> {
        let path = path.as_ref();
        if path.is_file() {
            return Self::load(path).map(Some);
        }
        match FileManager::global() {
            Ok(manager) => match manager.read_asset_to_string(&path.to_string_lossy()) {
                Ok(source) => Self::from_source(&source, DocumentFormat::from_path(path)).map(Some),
                Err(FsError::NotFound(_)) => Ok(None),
                Err(error) => Err(OverlayError::Io {
                    path: path.to_string_lossy().into_owned(),
                    message: error.to_string(),
                }),
            },
            Err(_) => Ok(None),
        }
    }

    /// Serializes the overlay in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, OverlayError> {
        self.validate()?;
        format
            .serialize(self)
            .map_err(|message| OverlayError::Serialize {
                format: format.name(),
                message,
            })
    }

    /// Writes the overlay atomically to `path`.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), OverlayError> {
        let path = path.as_ref();
        let path_text = path.to_string_lossy().into_owned();
        let source = self.to_source(DocumentFormat::from_path(path))?;
        ignit_editor::atomic_write(path, &source).map_err(|error| OverlayError::Io {
            path: path_text,
            message: error.to_string(),
        })
    }

    fn validate(&self) -> Result<(), OverlayError> {
        if self.version != SCENE_OVERLAY_VERSION {
            return Err(OverlayError::UnsupportedVersion {
                version: self.version,
            });
        }
        let content_kind = match &self.content {
            SceneOverlayContent::Scene3D(_) => SceneKind::Scene3D,
            SceneOverlayContent::Scene2D(_) => SceneKind::Scene2D,
        };
        if self.kind != content_kind {
            return Err(OverlayError::KindMismatch {
                expected: self.kind,
                found: content_kind,
            });
        }
        Ok(())
    }

    /// Applies this overlay to `base`, returning the effective scene.
    pub fn apply(&self, base: &SceneDocument) -> Result<AppliedOverlay, OverlayError> {
        self.validate()?;
        if base.kind() != self.kind {
            return Err(OverlayError::KindMismatch {
                expected: self.kind,
                found: base.kind(),
            });
        }
        match &self.content {
            SceneOverlayContent::Scene3D(overlay) => {
                let base_scene = base.as_scene_3d().ok_or(OverlayError::KindMismatch {
                    expected: SceneKind::Scene3D,
                    found: base.kind(),
                })?;
                let mut scene = base_scene.clone();
                let diagnostics = apply_3d(&mut scene, overlay)?;
                let document = SceneDocument::scene_3d(scene).with_layers(base.layers.clone());
                Ok(AppliedOverlay {
                    document,
                    diagnostics,
                })
            }
            SceneOverlayContent::Scene2D(overlay) => {
                let base_scene = base.as_scene_2d().ok_or(OverlayError::KindMismatch {
                    expected: SceneKind::Scene2D,
                    found: base.kind(),
                })?;
                let mut scene = base_scene.clone();
                let diagnostics = apply_2d(&mut scene, overlay)?;
                let document = SceneDocument::scene_2d(scene).with_layers(base.layers.clone());
                Ok(AppliedOverlay {
                    document,
                    diagnostics,
                })
            }
        }
    }

    /// Computes the minimal overlay that transforms `base` into `effective`.
    pub fn diff(base: &SceneDocument, effective: &SceneDocument) -> Result<Self, OverlayError> {
        if base.kind() != effective.kind() {
            return Err(OverlayError::KindMismatch {
                expected: base.kind(),
                found: effective.kind(),
            });
        }
        match base.kind() {
            SceneKind::Scene3D => {
                let base_scene = base.as_scene_3d().ok_or(OverlayError::KindMismatch {
                    expected: SceneKind::Scene3D,
                    found: base.kind(),
                })?;
                let effective_scene =
                    effective.as_scene_3d().ok_or(OverlayError::KindMismatch {
                        expected: SceneKind::Scene3D,
                        found: effective.kind(),
                    })?;
                Ok(Self {
                    version: SCENE_OVERLAY_VERSION,
                    kind: SceneKind::Scene3D,
                    content: SceneOverlayContent::Scene3D(Box::new(diff_3d(
                        base_scene,
                        effective_scene,
                    )?)),
                })
            }
            SceneKind::Scene2D => {
                let base_scene = base.as_scene_2d().ok_or(OverlayError::KindMismatch {
                    expected: SceneKind::Scene2D,
                    found: base.kind(),
                })?;
                let effective_scene =
                    effective.as_scene_2d().ok_or(OverlayError::KindMismatch {
                        expected: SceneKind::Scene2D,
                        found: effective.kind(),
                    })?;
                Ok(Self {
                    version: SCENE_OVERLAY_VERSION,
                    kind: SceneKind::Scene2D,
                    content: SceneOverlayContent::Scene2D(Box::new(diff_2d(
                        base_scene,
                        effective_scene,
                    )?)),
                })
            }
            SceneKind::Ui => Err(OverlayError::KindMismatch {
                expected: SceneKind::Scene3D,
                found: SceneKind::Ui,
            }),
        }
    }
}

fn apply_setting<T: Clone>(target: &mut Option<T>, setting: &OverlaySetting<T>) {
    match setting {
        OverlaySetting::Inherit => {}
        OverlaySetting::Set(value) => *target = Some(value.clone()),
        OverlaySetting::Clear => *target = None,
    }
}

fn diff_setting<T: PartialEq + Clone>(
    base: &Option<T>,
    effective: &Option<T>,
) -> OverlaySetting<T> {
    match (base, effective) {
        (None, None) => OverlaySetting::Inherit,
        (Some(_), None) => OverlaySetting::Clear,
        (None, Some(value)) => OverlaySetting::Set(value.clone()),
        (Some(base), Some(effective)) if base != effective => {
            OverlaySetting::Set(effective.clone())
        }
        _ => OverlaySetting::Inherit,
    }
}

fn require_id<'a>(
    id: Option<&'a str>,
    category: &'static str,
    index: usize,
) -> Result<&'a str, OverlayError> {
    match id.filter(|value| !value.trim().is_empty()) {
        Some(id) => Ok(id),
        None => Err(OverlayError::MissingId { category, index }),
    }
}

fn collect_ids<'a, T>(
    items: &'a [T],
    category: &'static str,
    id: impl Fn(&T) -> Option<&str>,
) -> Result<BTreeMap<String, &'a T>, OverlayError> {
    let mut map = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let id = require_id(id(item), category, index)?;
        if map.insert(id.to_string(), item).is_some() {
            return Err(OverlayError::DuplicateId {
                category,
                id: id.to_string(),
            });
        }
    }
    Ok(map)
}

fn diff_records<T: Clone + PartialEq>(
    base: &[T],
    effective: &[T],
    category: &'static str,
    id: impl Fn(&T) -> Option<&str> + Copy,
    mut override_item: impl FnMut(T),
    mut add_item: impl FnMut(T),
    mut remove_item: impl FnMut(String),
) -> Result<(), OverlayError> {
    let base_map = collect_ids(base, category, id)?;
    let effective_map = collect_ids(effective, category, id)?;
    for (item_id, item) in &base_map {
        match effective_map.get(item_id) {
            Some(effective_item) if *effective_item != *item => {
                override_item((**effective_item).clone())
            }
            Some(_) => {}
            None => remove_item((*item_id).clone()),
        }
    }
    for (item_id, item) in &effective_map {
        if !base_map.contains_key(item_id) {
            add_item((**item).clone());
        }
    }
    Ok(())
}

fn apply_records<T: Clone + PartialEq>(
    target: &mut Vec<T>,
    category: &'static str,
    overrides: &[T],
    additions: &[T],
    removals: &[String],
    id: impl Fn(&T) -> Option<&str> + Copy,
    mut diagnostics: Vec<String>,
) -> Result<Vec<String>, OverlayError> {
    collect_ids(target, category, id)?;
    let override_map = collect_ids(overrides, category, id)?;
    let addition_map = collect_ids(additions, category, id);
    if let Err(error) = &addition_map {
        diagnostics.push(error.to_string());
    }
    for (item_id, item) in override_map {
        if let Some(index) = target
            .iter()
            .position(|candidate| id(candidate).is_some_and(|candidate_id| candidate_id == item_id))
        {
            target[index] = item.clone();
        } else {
            diagnostics.push(format!(
                "stale {category} override '{item_id}' ignored because it is not in the base scene"
            ));
        }
    }
    for item_id in removals {
        let before = target.len();
        target.retain(|candidate| id(candidate) != Some(item_id.as_str()));
        if target.len() == before {
            diagnostics.push(format!(
                "stale {category} removal '{item_id}' ignored because it is not in the base scene"
            ));
        }
    }
    if let Ok(additions) = addition_map {
        for (item_id, item) in additions {
            let exists = target
                .iter()
                .any(|candidate| id(candidate) == Some(item_id.as_str()));
            if exists {
                diagnostics.push(format!(
                    "{category} addition '{item_id}' conflicts with an existing item and was ignored"
                ));
            } else {
                target.push(item.clone());
            }
        }
    }
    Ok(diagnostics)
}

fn apply_3d(
    scene: &mut SceneBuilder,
    overlay: &Scene3DOverlay,
) -> Result<Vec<String>, OverlayError> {
    let mut diagnostics = Vec::new();
    diagnostics = apply_records(
        &mut scene.entities,
        "entity",
        &overlay.override_entities,
        &overlay.add_entities,
        &overlay.remove_entities,
        |entity| entity.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.groups,
        "group",
        &overlay.override_groups,
        &overlay.add_groups,
        &overlay.remove_groups,
        |group| group.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.models,
        "model",
        &overlay.override_models,
        &overlay.add_models,
        &overlay.remove_models,
        |model| model.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.lights,
        "light",
        &overlay.override_lights,
        &overlay.add_lights,
        &overlay.remove_lights,
        |light| light.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.audio_sources,
        "audio source",
        &overlay.override_audio_sources,
        &overlay.add_audio_sources,
        &overlay.remove_audio_sources,
        |source| source.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.audio_zones,
        "audio zone",
        &overlay.override_audio_zones,
        &overlay.add_audio_zones,
        &overlay.remove_audio_zones,
        |zone| zone.id.as_deref(),
        diagnostics,
    )?;
    for (name, material) in &overlay.override_materials {
        if scene.materials.contains_key(name) {
            scene.materials.insert(name.clone(), material.clone());
        } else {
            diagnostics.push(format!(
                "stale material override '{name}' ignored because it is not in the base scene"
            ));
        }
    }
    for (name, material) in &overlay.add_materials {
        if scene.materials.contains_key(name) {
            diagnostics.push(format!(
                "material addition '{name}' conflicts with an existing material and was ignored"
            ));
        } else {
            scene.materials.insert(name.clone(), material.clone());
        }
    }
    for name in &overlay.remove_materials {
        if !scene.materials.contains_key(name) {
            diagnostics.push(format!(
                "stale material removal '{name}' ignored because it is not in the base scene"
            ));
            continue;
        }
        if scene.entities.iter().any(|entity| &entity.material == name) {
            diagnostics.push(format!(
                "material '{name}' is still referenced and was not removed"
            ));
            continue;
        }
        scene.materials.remove(name);
    }
    let node_ids: BTreeSet<String> = scene
        .groups
        .iter()
        .filter_map(|group| group.id.clone())
        .chain(scene.entities.iter().filter_map(|entity| entity.id.clone()))
        .chain(scene.models.iter().filter_map(|model| model.id.clone()))
        .collect();
    scene
        .parents
        .retain(|parent| node_ids.contains(&parent.child) && node_ids.contains(&parent.parent));
    for child in &overlay.unparent {
        scene.parents.retain(|parent| &parent.child != child);
    }
    for relation in &overlay.parents {
        if let Err(error) = scene.set_parent(relation.child.clone(), Some(relation.parent.clone()))
        {
            diagnostics.push(format!("overlay parent relationship ignored: {error}"));
        }
    }
    apply_setting(&mut scene.camera, &overlay.camera);
    apply_setting(&mut scene.environment, &overlay.environment);
    if let Err(error) = scene.validate_hierarchy() {
        diagnostics.push(format!("scene hierarchy diagnostic: {error}"));
    }
    Ok(diagnostics)
}

fn apply_2d(scene: &mut Scene2D, overlay: &Scene2DOverlay) -> Result<Vec<String>, OverlayError> {
    let mut diagnostics = Vec::new();
    diagnostics = apply_records(
        &mut scene.shapes,
        "shape",
        &overlay.override_shapes,
        &overlay.add_shapes,
        &overlay.remove_shapes,
        |shape| shape.id.as_deref(),
        diagnostics,
    )?;
    diagnostics = apply_records(
        &mut scene.groups,
        "group",
        &overlay.override_groups,
        &overlay.add_groups,
        &overlay.remove_groups,
        |group| group.id.as_deref(),
        diagnostics,
    )?;
    let node_ids: BTreeSet<String> = scene
        .groups
        .iter()
        .filter_map(|group| group.id.clone())
        .chain(scene.shapes.iter().filter_map(|shape| shape.id.clone()))
        .collect();
    scene
        .parents
        .retain(|parent| node_ids.contains(&parent.child) && node_ids.contains(&parent.parent));
    for child in &overlay.unparent {
        scene.parents.retain(|parent| &parent.child != child);
    }
    for relation in &overlay.parents {
        if let Err(error) = scene.set_parent(relation.child.clone(), Some(relation.parent.clone()))
        {
            diagnostics.push(format!("overlay parent relationship ignored: {error}"));
        }
    }
    apply_setting(&mut scene.camera, &overlay.camera);
    apply_setting(&mut scene.physics, &overlay.physics);
    apply_setting(&mut scene.background, &overlay.background);
    Ok(diagnostics)
}

fn diff_3d(base: &SceneBuilder, effective: &SceneBuilder) -> Result<Scene3DOverlay, OverlayError> {
    let mut overlay = Scene3DOverlay::default();
    diff_records(
        &base.entities,
        &effective.entities,
        "entity",
        |item| item.id.as_deref(),
        |item| overlay.override_entities.push(item),
        |item| overlay.add_entities.push(item),
        |id| overlay.remove_entities.push(id),
    )?;
    diff_records(
        &base.groups,
        &effective.groups,
        "group",
        |item| item.id.as_deref(),
        |item| overlay.override_groups.push(item),
        |item| overlay.add_groups.push(item),
        |id| overlay.remove_groups.push(id),
    )?;
    diff_records(
        &base.models,
        &effective.models,
        "model",
        |item| item.id.as_deref(),
        |item| overlay.override_models.push(item),
        |item| overlay.add_models.push(item),
        |id| overlay.remove_models.push(id),
    )?;
    diff_records(
        &base.lights,
        &effective.lights,
        "light",
        |item| item.id.as_deref(),
        |item| overlay.override_lights.push(item),
        |item| overlay.add_lights.push(item),
        |id| overlay.remove_lights.push(id),
    )?;
    diff_records(
        &base.audio_sources,
        &effective.audio_sources,
        "audio source",
        |item| item.id.as_deref(),
        |item| overlay.override_audio_sources.push(item),
        |item| overlay.add_audio_sources.push(item),
        |id| overlay.remove_audio_sources.push(id),
    )?;
    diff_records(
        &base.audio_zones,
        &effective.audio_zones,
        "audio zone",
        |item| item.id.as_deref(),
        |item| overlay.override_audio_zones.push(item),
        |item| overlay.add_audio_zones.push(item),
        |id| overlay.remove_audio_zones.push(id),
    )?;
    for (name, material) in &base.materials {
        match effective.materials.get(name) {
            Some(effective_material) if effective_material != material => {
                overlay
                    .override_materials
                    .insert(name.clone(), effective_material.clone());
            }
            Some(_) => {}
            None => overlay.remove_materials.push(name.clone()),
        }
    }
    for (name, material) in &effective.materials {
        if !base.materials.contains_key(name) {
            overlay.add_materials.insert(name.clone(), material.clone());
        }
    }
    for node_id in base
        .groups
        .iter()
        .filter_map(|group| group.id.as_deref())
        .chain(
            base.entities
                .iter()
                .filter_map(|entity| entity.id.as_deref()),
        )
        .chain(base.models.iter().filter_map(|model| model.id.as_deref()))
    {
        let base_parent = base.parent_of(node_id);
        match effective.parent_of(node_id) {
            None if base_parent.is_some() => overlay.unparent.push(node_id.to_string()),
            Some(parent) if Some(parent) != base_parent => {
                overlay.parents.push(SceneParent {
                    child: node_id.to_string(),
                    parent: parent.to_string(),
                });
            }
            _ => {}
        }
    }
    for node_id in effective
        .groups
        .iter()
        .filter_map(|group| group.id.as_deref())
        .chain(
            effective
                .entities
                .iter()
                .filter_map(|entity| entity.id.as_deref()),
        )
        .chain(
            effective
                .models
                .iter()
                .filter_map(|model| model.id.as_deref()),
        )
    {
        if !base.node_exists(node_id)
            && let Some(parent) = effective.parent_of(node_id)
        {
            overlay.parents.push(SceneParent {
                child: node_id.to_string(),
                parent: parent.to_string(),
            });
        }
    }
    overlay.camera = diff_setting(&base.camera, &effective.camera);
    overlay.environment = diff_setting(&base.environment, &effective.environment);
    Ok(overlay)
}

fn diff_2d(base: &Scene2D, effective: &Scene2D) -> Result<Scene2DOverlay, OverlayError> {
    let mut overlay = Scene2DOverlay::default();
    diff_records(
        &base.shapes,
        &effective.shapes,
        "shape",
        |item| item.id.as_deref(),
        |item| overlay.override_shapes.push(item),
        |item| overlay.add_shapes.push(item),
        |id| overlay.remove_shapes.push(id),
    )?;
    diff_records(
        &base.groups,
        &effective.groups,
        "group",
        |item| item.id.as_deref(),
        |item| overlay.override_groups.push(item),
        |item| overlay.add_groups.push(item),
        |id| overlay.remove_groups.push(id),
    )?;
    for node_id in base
        .groups
        .iter()
        .filter_map(|group| group.id.as_deref())
        .chain(base.shapes.iter().filter_map(|shape| shape.id.as_deref()))
    {
        let base_parent = base.parent_of(node_id);
        match effective.parent_of(node_id) {
            None if base_parent.is_some() => overlay.unparent.push(node_id.to_string()),
            Some(parent) if Some(parent) != base_parent => {
                overlay.parents.push(ignit_2d::Scene2DParent {
                    child: node_id.to_string(),
                    parent: parent.to_string(),
                });
            }
            _ => {}
        }
    }
    for node_id in effective
        .groups
        .iter()
        .filter_map(|group| group.id.as_deref())
        .chain(
            effective
                .shapes
                .iter()
                .filter_map(|shape| shape.id.as_deref()),
        )
    {
        if !base.node_exists(node_id)
            && let Some(parent) = effective.parent_of(node_id)
        {
            overlay.parents.push(ignit_2d::Scene2DParent {
                child: node_id.to_string(),
                parent: parent.to_string(),
            });
        }
    }
    overlay.camera = diff_setting(&base.camera, &effective.camera);
    overlay.physics = diff_setting(&base.physics, &effective.physics);
    overlay.background = diff_setting(&base.background, &effective.background);
    Ok(overlay)
}
