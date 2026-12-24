//! Asset-root scene loading, layer resolution, and cycle validation.
//!
//! [`resolve_scene_document`] loads a root scene through a
//! [`SceneDocumentSource`], then recursively resolves every [`SceneLayer`]
//! reference by its asset-root logical path. Missing files, duplicate layer
//! IDs, local path problems, direct self-references, and indirect layer cycles
//! are reported as structured [`SceneDocumentError`] values.
//!
//! Resolution is data-level only and has no ECS dependency. Hidden/invisible
//! layers are still resolved and validated so toggling visibility cannot expose
//! a broken reference later.
//!
//! ```
//! use ignit_scene_document::{
//!     MemorySceneSource, SceneDocument, SceneLayer, resolve_scene_document,
//! };
//! use ignit_procgeo::scene::SceneBuilder;
//!
//! let source = MemorySceneSource::new()
//!     .insert_scene(
//!         "Scenes/root.ron",
//!         &SceneDocument::scene_3d(SceneBuilder::new()).with_layer(
//!             SceneLayer::new("props", "Scenes/props.ron"),
//!         ),
//!     )
//!     .unwrap()
//!     .insert_scene("Scenes/props.ron", &SceneDocument::scene_3d(SceneBuilder::new()))
//!     .unwrap();
//!
//! let resolved = resolve_scene_document("Scenes/root.ron", &source).unwrap();
//! assert_eq!(resolved.layers[0].scene.path, "Scenes/props.ron");
//! ```

use std::collections::HashMap;

use ignit_file_manager::{FileManager, FsError};
use ignit_serialization::DocumentFormat;

use crate::document::{SceneDocument, SceneDocumentError, SceneLayer};

/// Source of scene document text keyed by asset-root logical path.
pub trait SceneDocumentSource {
    /// Reads the raw scene document source at an asset-root logical path.
    fn read_scene_source(&self, path: &str) -> Result<String, SceneDocumentError>;
}

impl SceneDocumentSource for FileManager {
    fn read_scene_source(&self, path: &str) -> Result<String, SceneDocumentError> {
        self.read_asset_to_string(path)
            .map_err(|error| match error {
                FsError::NotFound(missing) => SceneDocumentError::MissingScene {
                    path: missing,
                    referenced_by: None,
                    layer_id: None,
                },
                other => SceneDocumentError::Read {
                    path: path.to_string(),
                    message: other.to_string(),
                },
            })
    }
}

impl<F> SceneDocumentSource for F
where
    F: Fn(&str) -> Result<String, SceneDocumentError>,
{
    fn read_scene_source(&self, path: &str) -> Result<String, SceneDocumentError> {
        self(path)
    }
}

/// In-memory scene source useful for tests, tools, and editor previews.
#[derive(Clone, Debug, Default)]
pub struct MemorySceneSource {
    sources: HashMap<String, String>,
}

impl MemorySceneSource {
    /// Creates an empty source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts raw scene source text for `path`.
    pub fn insert_source(mut self, path: impl Into<String>, source: impl Into<String>) -> Self {
        self.sources.insert(path.into(), source.into());
        self
    }

    /// Serializes `document` in the format selected by `path`'s extension and
    /// inserts it.
    pub fn insert_scene(
        mut self,
        path: impl Into<String>,
        document: &SceneDocument,
    ) -> Result<Self, SceneDocumentError> {
        let path = path.into();
        let source = document.to_source(DocumentFormat::from_path(&path))?;
        self.sources.insert(path, source);
        Ok(self)
    }

    /// Removes a stored scene source.
    pub fn remove(&mut self, path: &str) -> Option<String> {
        self.sources.remove(path)
    }

    /// Returns whether a path exists in this source.
    pub fn contains(&self, path: &str) -> bool {
        self.sources.contains_key(path)
    }
}

impl SceneDocumentSource for MemorySceneSource {
    fn read_scene_source(&self, path: &str) -> Result<String, SceneDocumentError> {
        self.sources
            .get(path)
            .cloned()
            .ok_or_else(|| SceneDocumentError::MissingScene {
                path: path.to_string(),
                referenced_by: None,
                layer_id: None,
            })
    }
}

/// One resolved layer and its recursively resolved scene tree.
#[derive(Clone, Debug)]
pub struct ResolvedLayer {
    /// The declaring layer entry, including ID, label, path, and visibility.
    pub layer: SceneLayer,
    /// The loaded and recursively resolved target scene.
    pub scene: Box<ResolvedScene>,
}

/// A scene document with every layer reference resolved and validated.
#[derive(Clone, Debug)]
pub struct ResolvedScene {
    /// Asset-root logical path this scene was loaded from.
    pub path: String,
    /// Parsed unified scene document (legacy sources are normalized on load).
    pub document: SceneDocument,
    /// Resolved child layers in declaration order.
    pub layers: Vec<ResolvedLayer>,
}

impl ResolvedScene {
    /// Looks up a direct child layer by its stable ID.
    pub fn layer(&self, id: &str) -> Option<&ResolvedLayer> {
        self.layers.iter().find(|layer| layer.layer.id == id)
    }

    /// Counts scene documents in this resolved tree, including this one.
    pub fn scene_count(&self) -> usize {
        1 + self
            .layers
            .iter()
            .map(|layer| layer.scene.scene_count())
            .sum::<usize>()
    }

    /// Counts layer references in this resolved tree.
    pub fn layer_count(&self) -> usize {
        self.layers
            .iter()
            .map(|layer| 1 + layer.scene.layer_count())
            .sum()
    }
}

/// Loads `root_path` from `source` and resolves every layer reference.
///
/// The root path and every layer path are asset-root logical paths (forward
/// slashes, relative to the runtime `Assets/` root). The returned tree keeps
/// declaration order, including layers with `visible == false`.
pub fn resolve_scene_document(
    root_path: &str,
    source: &dyn SceneDocumentSource,
) -> Result<ResolvedScene, SceneDocumentError> {
    let mut stack = Vec::new();
    resolve_path(root_path, source, &mut stack)
}

/// Resolves layer references for an already-loaded scene document.
///
/// This is used by editors that hold unsaved in-memory documents and by
/// runtime callers that have parsed the root document themselves. When
/// `owner_path` is known it is included in direct self-reference and cycle
/// validation; otherwise only cycles among referenced scenes are detected.
pub fn resolve_scene_document_data(
    document: SceneDocument,
    owner_path: Option<&str>,
    source: &dyn SceneDocumentSource,
) -> Result<ResolvedScene, SceneDocumentError> {
    document.validate()?;
    if let Some(owner_path) = owner_path {
        document.validate_with_path(owner_path)?;
    }
    let mut stack = Vec::new();
    if let Some(owner_path) = owner_path {
        stack.push(owner_path.to_string());
    }
    let result = resolve_layers(&document, owner_path, source, &mut stack);
    if owner_path.is_some() {
        stack.pop();
    }
    let layers = result?;
    Ok(ResolvedScene {
        path: owner_path.unwrap_or("").to_string(),
        document,
        layers,
    })
}

/// Loads and resolves a scene through the process-wide global
/// [`FileManager`] asset root.
pub fn resolve_scene_document_from_file_manager(
    root_path: &str,
) -> Result<ResolvedScene, SceneDocumentError> {
    let manager = FileManager::global().map_err(|error| SceneDocumentError::Read {
        path: root_path.to_string(),
        message: error.to_string(),
    })?;
    resolve_scene_document(root_path, manager)
}

fn resolve_path(
    path: &str,
    source: &dyn SceneDocumentSource,
    stack: &mut Vec<String>,
) -> Result<ResolvedScene, SceneDocumentError> {
    let text = source.read_scene_source(path)?;
    let document = SceneDocument::from_source_for_path(&text, path)?;
    document.validate_with_path(path)?;
    stack.push(path.to_string());
    let result = resolve_layers(&document, Some(path), source, stack);
    stack.pop();
    let layers = result?;
    Ok(ResolvedScene {
        path: path.to_string(),
        document,
        layers,
    })
}

fn resolve_layers(
    document: &SceneDocument,
    owner_path: Option<&str>,
    source: &dyn SceneDocumentSource,
    stack: &mut Vec<String>,
) -> Result<Vec<ResolvedLayer>, SceneDocumentError> {
    let mut layers = Vec::with_capacity(document.layers.len());
    for layer in &document.layers {
        if let Some(start) = stack.iter().position(|candidate| candidate == &layer.path) {
            let mut chain = stack[start..].to_vec();
            chain.push(layer.path.clone());
            return Err(SceneDocumentError::LayerCycle { chain });
        }
        match resolve_path(&layer.path, source, stack) {
            Ok(scene) => layers.push(ResolvedLayer {
                layer: layer.clone(),
                scene: Box::new(scene),
            }),
            Err(SceneDocumentError::MissingScene {
                path: missing,
                referenced_by: None,
                layer_id: None,
            }) => {
                return Err(SceneDocumentError::MissingScene {
                    path: missing,
                    referenced_by: owner_path.map(str::to_string),
                    layer_id: Some(layer.id.clone()),
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(layers)
}
