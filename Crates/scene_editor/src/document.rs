//! `EditorDocument` implementation for procedural scene documents.

use std::collections::HashSet;
use std::path::Path;

use cgmath::{Matrix4, SquareMatrix};
use ignit_editor::{
    Diagnostic, EditorCommand, EditorDocument, OutlinerItem, PropertyDescriptor, PropertyKind,
    PropertyValue, Selection, Snapshot,
};
use ignit_math::Transform;
use ignit_procgeo::scene::{
    EntityDescriptor, SceneAudioAcoustics, SceneAudioAttenuation, SceneAudioBus,
    SceneAudioHrtfQuality, SceneAudioSource, SceneAudioTrigger, SceneAudioTriggerMode,
    SceneAudioZone, SceneAudioZoneShape, SceneBuilder, SceneGroup, SceneLightKind, SceneMaterial,
    SceneModel, SceneShape, TransformDef,
};
use ignit_scene_document::{SceneDocument, SceneKind, SceneLayer, SceneOverlay, layers};
use ignit_serialization::DocumentFormat;

#[derive(Clone, Debug)]
struct SceneSnapshot {
    scene: SceneBuilder,
    layers: Vec<SceneLayer>,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

/// One editable procedural scene.
pub struct SceneEditorDocument {
    scene: SceneBuilder,
    layers: Vec<SceneLayer>,
    overlay_base: Option<SceneBuilder>,
    path: Option<String>,
    title: String,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

impl SceneEditorDocument {
    /// Wraps an existing scene, assigning unique IDs to any unnamed items and
    /// refreshing diagnostics.
    ///
    /// ```
    /// use ignit_procgeo::scene::SceneBuilder;
    /// use ignit_scene_editor::SceneEditorDocument;
    ///
    /// let document = SceneEditorDocument::new(SceneBuilder::new());
    /// assert!(document.scene().entities.is_empty());
    /// ```
    pub fn new(scene: SceneBuilder) -> Self {
        let mut scene = scene;
        ensure_ids(&mut scene);
        let mut document = Self {
            scene,
            layers: Vec::new(),
            overlay_base: None,
            path: None,
            title: "Untitled Scene".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics: Vec::new(),
        };
        document.refresh_diagnostics();
        document
    }

    /// Wraps a unified scene document, requiring 3D scene content.
    pub fn from_scene_document(document: SceneDocument) -> Result<Self, String> {
        if document.kind != SceneKind::Scene3D {
            return Err(format!(
                "expected a 3D scene document, found {}",
                document.kind
            ));
        }
        let scene = document
            .as_scene_3d()
            .cloned()
            .ok_or_else(|| "scene document does not contain 3D content".to_string())?;
        let layers = document.layers;
        let mut editor = Self::new(scene);
        editor.layers = layers;
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Wraps a base and effective scene as an overlay-edited document.
    ///
    /// Saves write only the sparse changes relative to `base`; the base item
    /// records are never rewritten. Both scenes must use stable IDs.
    pub fn from_overlay(base: SceneDocument, effective: SceneDocument) -> Result<Self, String> {
        if base.kind != SceneKind::Scene3D || effective.kind != SceneKind::Scene3D {
            return Err("overlay editing requires 3D scene documents".to_string());
        }
        let base_scene = base
            .as_scene_3d()
            .cloned()
            .ok_or_else(|| "base document has no 3D scene".to_string())?;
        SceneOverlay::diff(&base, &base).map_err(|error| error.to_string())?;
        let mut editor = Self::from_scene_document(effective)?;
        editor.overlay_base = Some(base_scene);
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Returns the code-built base when this document saves sparse overlays.
    pub fn overlay_base(&self) -> Option<&SceneBuilder> {
        self.overlay_base.as_ref()
    }

    /// Computes the sparse overlay between the base and current scene.
    pub fn to_overlay(&self) -> Result<Option<SceneOverlay>, String> {
        let Some(base) = &self.overlay_base else {
            return Ok(None);
        };
        let base_document = SceneDocument::scene_3d(base.clone());
        SceneOverlay::diff(&base_document, &self.to_document())
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Parses a scene document from `source` using the given document format.
    ///
    /// Unified scene documents and legacy `SceneBuilder` sources are accepted.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        let document =
            SceneDocument::from_source(source, format).map_err(|error| error.to_string())?;
        Self::from_scene_document(document)
    }

    /// Parses a scene document from RON source text.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Loads a scene document from `path`, falling back to the global
    /// [`ignit_file_manager::FileManager`] for packaged assets.
    ///
    /// The document format is chosen from the file extension, and a successful
    /// load records the path as the document's path.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let document = SceneDocument::load(path).map_err(|error| error.to_string())?;
        let mut document = Self::from_scene_document(document)?;
        document.set_path(path.to_string_lossy().into_owned());
        Ok(document)
    }

    /// Builds the unified scene document envelope for this editor document.
    pub fn to_document(&self) -> SceneDocument {
        SceneDocument::scene_3d(self.scene.clone()).with_layers(self.layers.clone())
    }

    /// Ordered layer references attached to this scene.
    pub fn layers(&self) -> &[SceneLayer] {
        &self.layers
    }

    /// Adds a visible UI/scene layer for `path`, returning its outliner ID.
    pub fn add_layer(&mut self, path: &str) -> Result<String, String> {
        let layer = layers::layer_for_path(&self.layers, path);
        let id = layer.id.clone();
        let mut candidate = self.layers.clone();
        candidate.push(layer);
        validate_scene_layers_owned(&candidate, self.path.as_deref())?;
        self.layers = candidate;
        let selection = layers::layer_selection_id(&id);
        self.selection = Selection::single(selection.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(selection)
    }

    /// The current editable scene data.
    pub fn scene(&self) -> &SceneBuilder {
        &self.scene
    }

    /// Mutable access to the scene data for direct edits outside the shell's
    /// property and command paths.
    pub fn scene_mut(&mut self) -> &mut SceneBuilder {
        &mut self.scene
    }

    /// The document's file path, if it has been loaded from or saved to one.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// Sets the document path and updates the tab title to its file name.
    pub fn set_path(&mut self, path: impl Into<String>) {
        let path = path.into();
        let title = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        self.path = Some(path);
        self.title = title;
    }

    /// Serializes the unified scene document in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        let document = self.to_document();
        document.validate().map_err(|error| error.to_string())?;
        document
            .to_source(format)
            .map_err(|error| error.to_string())
    }

    /// Serializes the document as RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Index of the selected entity in [`scene`](Self::scene)'s entity list.
    pub fn selected_entity(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene.entities.iter().position(|entity| {
            entity
                .id
                .as_deref()
                .is_some_and(|candidate| candidate == id)
        })
    }

    /// Index of the selected glTF model in [`scene`](Self::scene)'s model list.
    pub fn selected_model(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene
            .models
            .iter()
            .position(|model| model.id.as_deref().is_some_and(|candidate| candidate == id))
    }

    /// Index of the selected transform group in [`scene`](Self::scene).
    pub fn selected_group(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene
            .groups
            .iter()
            .position(|group| group.id.as_deref() == Some(id))
    }

    /// Appends a transform group, assigning a unique ID when absent and
    /// selecting it.
    pub fn add_group(&mut self, mut group: SceneGroup) -> String {
        let id = match group.id.take() {
            Some(id) if !id.trim().is_empty() && !self.id_in_use(&id) => id,
            _ => self.unique_id("group"),
        };
        group.id = Some(id.clone());
        self.scene.groups.push(group);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    /// Returns the group new items should be parented to.
    ///
    /// A selected group is the insertion target; when a child is selected the
    /// child's parent group is used so repeated adds stay inside the same
    /// group.
    pub fn insertion_parent(&self) -> Option<String> {
        let primary = self.selection.primary()?;
        if self
            .scene
            .groups
            .iter()
            .any(|group| group.id.as_deref() == Some(primary))
        {
            return Some(primary.to_string());
        }
        self.scene.parent_of(primary).map(str::to_string)
    }

    /// Parent groups the current selection can be moved into.
    ///
    /// Selected groups and their descendants are excluded so a move cannot
    /// create a hierarchy cycle.
    pub fn parent_group_candidates(&self) -> Vec<(String, String)> {
        let selected: HashSet<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| hierarchy_node_exists(&self.scene, id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        for group in &self.scene.groups {
            let Some(id) = group.id.as_deref() else {
                continue;
            };
            if selected.contains(id) || has_ancestor_in(&self.scene, id, &selected) {
                continue;
            }
            let label = group
                .label
                .as_deref()
                .filter(|label| !label.is_empty())
                .unwrap_or(id);
            candidates.push((id.to_string(), label.to_string()));
        }
        candidates
    }

    /// Reparents selected groups, entities, and models under `parent`.
    ///
    /// Passing `None` moves them to the scene root. World transforms are
    /// preserved, and all changes are applied as one undoable revision.
    pub fn reparent_selection(&mut self, parent: Option<&str>) -> Result<usize, String> {
        let selected: Vec<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| hierarchy_node_exists(&self.scene, id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err("select a group, entity, or model to move".to_string());
        }
        if let Some(parent) = parent {
            if !self
                .scene
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(parent))
            {
                return Err(format!("parent group '{parent}' does not exist"));
            }
            if selected.iter().any(|id| id == parent) {
                return Err("a group cannot be moved into itself".to_string());
            }
        }
        let mut candidate = self.scene.clone();
        let parent_world = parent.and_then(|parent| self.scene.world_transform(parent));
        for id in &selected {
            let world = node_world_transform(&self.scene, id)
                .ok_or_else(|| format!("scene node '{id}' does not exist"))?;
            let local = parent_world
                .as_ref()
                .map(|parent_world| local_transform_between(parent_world, &world))
                .unwrap_or_else(|| world.clone());
            set_node_effective_local(&mut candidate, id, &local)?;
            candidate.set_parent(id.clone(), parent.map(str::to_string))?;
        }
        self.scene = candidate;
        self.touch();
        self.refresh_diagnostics();
        Ok(selected.len())
    }

    /// Wraps the selected groups, entities, and models in a new parent group.
    ///
    /// World transforms are preserved and the new group becomes the selection.
    pub fn group_selection(&mut self) -> Result<String, String> {
        let selected: HashSet<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| hierarchy_node_exists(&self.scene, id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err("select a group, entity, or model to group".to_string());
        }
        let top: Vec<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| selected.contains(*id))
            .filter(|id| !has_ancestor_in(&self.scene, id, &selected))
            .cloned()
            .collect();
        let id = self.unique_id("group");
        let mut candidate = self.scene.clone();
        candidate.groups.push(SceneGroup {
            id: Some(id.clone()),
            label: Some("Group".to_string()),
            transform: TransformDef::default(),
        });
        for node in &top {
            let world = node_world_transform(&self.scene, node)
                .ok_or_else(|| format!("scene node '{node}' does not exist"))?;
            set_node_effective_local(&mut candidate, node, &world)?;
            candidate.set_parent(node.clone(), Some(id.clone()))?;
        }
        self.scene = candidate;
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(id)
    }

    /// Removes selected groups and promotes their children to the parent.
    ///
    /// Children keep their world transforms. Returns the number of removed
    /// groups.
    pub fn ungroup_selection(&mut self) -> Result<usize, String> {
        let mut groups: Vec<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| {
                self.scene
                    .groups
                    .iter()
                    .any(|group| group.id.as_deref() == Some(id.as_str()))
            })
            .cloned()
            .collect();
        if groups.is_empty() {
            return Err("select a group to ungroup".to_string());
        }
        groups.sort_by_key(|id| std::cmp::Reverse(hierarchy_depth(&self.scene, id)));
        let mut candidate = self.scene.clone();
        for group_id in &groups {
            let parent = self.scene.parent_of(group_id).map(str::to_string);
            let children: Vec<String> = candidate
                .children_of(group_id)
                .into_iter()
                .map(str::to_string)
                .collect();
            let parent_world = parent
                .as_deref()
                .and_then(|id| self.scene.world_transform(id));
            for child in children {
                let world = node_world_transform(&self.scene, &child)
                    .ok_or_else(|| format!("scene node '{child}' does not exist"))?;
                let local = parent_world
                    .as_ref()
                    .map(|parent_world| local_transform_between(parent_world, &world))
                    .unwrap_or_else(|| world.clone());
                set_node_effective_local(&mut candidate, &child, &local)?;
                candidate.set_parent(child.clone(), parent.clone())?;
            }
            candidate
                .groups
                .retain(|group| group.id.as_deref() != Some(group_id.as_str()));
            candidate.parents.retain(|relationship| {
                relationship.child != *group_id && relationship.parent != *group_id
            });
        }
        let removed = groups.len();
        self.scene = candidate;
        self.selection = Selection::none();
        self.touch();
        self.refresh_diagnostics();
        Ok(removed)
    }

    /// Index of the selected light in [`scene`](Self::scene)'s light list.
    pub fn selected_light(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene
            .lights
            .iter()
            .position(|light| light.id.as_deref().is_some_and(|candidate| candidate == id))
    }

    /// Index of the selected audio source in [`scene`](Self::scene)'s source
    /// list.
    pub fn selected_audio_source(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene.audio_sources.iter().position(|source| {
            source
                .id
                .as_deref()
                .is_some_and(|candidate| candidate == id)
        })
    }

    /// Index of the selected audio zone in [`scene`](Self::scene)'s zone list.
    pub fn selected_audio_zone(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene
            .audio_zones
            .iter()
            .position(|zone| zone.id.as_deref().is_some_and(|candidate| candidate == id))
    }

    /// Whether the scene's authoring camera is the selected item.
    pub fn is_camera_selected(&self) -> bool {
        self.scene
            .camera
            .as_ref()
            .and_then(|camera| camera.id.as_deref())
            .is_some_and(|id| self.selection.primary() == Some(id))
    }

    /// Whether the scene environment is the selected item.
    pub fn is_environment_selected(&self) -> bool {
        self.selection.primary() == Some("__scene_environment") && self.scene.environment.is_some()
    }

    /// Indices of every selected procedural entity, in selection order.
    pub(crate) fn selected_entity_indices(&self) -> Vec<usize> {
        self.selection
            .ids()
            .iter()
            .filter_map(|id| {
                self.scene
                    .entities
                    .iter()
                    .position(|entity| entity.id.as_deref() == Some(id.as_str()))
            })
            .collect()
    }

    /// Indices of every selected model, in selection order.
    pub(crate) fn selected_model_indices(&self) -> Vec<usize> {
        self.selection
            .ids()
            .iter()
            .filter_map(|id| {
                self.scene
                    .models
                    .iter()
                    .position(|model| model.id.as_deref() == Some(id.as_str()))
            })
            .collect()
    }

    /// Resolved world placement transform for a group, entity, or model ID.
    pub(crate) fn transform_for_id(&self, id: &str) -> Option<TransformDef> {
        if let Some(model) = self
            .scene
            .models
            .iter()
            .find(|model| model.id.as_deref() == Some(id))
        {
            return Some(self.scene.model_world_transform(model));
        }
        self.scene.world_transform(id)
    }

    /// Placement transforms of all selected entities and models.
    pub(crate) fn selected_transform_targets(&self) -> Vec<(String, TransformDef)> {
        self.selection
            .ids()
            .iter()
            .filter_map(|id| {
                self.transform_for_id(id)
                    .map(|transform| (id.clone(), transform))
            })
            .collect()
    }

    /// Returns a world transform converted into the local frame of `id`.
    fn local_from_world(&self, id: &str, world: &TransformDef) -> TransformDef {
        let Some(parent) = self.scene.parent_of(id) else {
            return world.clone();
        };
        let Some(parent_world) = self.scene.world_transform(parent) else {
            return world.clone();
        };
        let parent_matrix: Matrix4<f32> = Transform::from(parent_world).to_matrix();
        let Some(inverse) = parent_matrix.invert() else {
            return world.clone();
        };
        let world_matrix: Matrix4<f32> = Transform::from(world.clone()).to_matrix();
        Transform::from_matrix(inverse * world_matrix).into()
    }

    /// Converts a world transform into a model's stored placement transform,
    /// accounting for the model's import adjustments.
    fn model_local_from_world(&self, index: usize, world: &TransformDef) -> TransformDef {
        let model = &self.scene.models[index];
        let parent_local = model
            .id
            .as_deref()
            .map(|id| self.local_from_world(id, world))
            .unwrap_or_else(|| world.clone());
        if model.import_adjustments.is_identity() {
            return parent_local;
        }
        let adjustments: Matrix4<f32> =
            Transform::from(model.import_adjustments.clone()).to_matrix();
        let Some(inverse) = adjustments.invert() else {
            return parent_local;
        };
        let local: Matrix4<f32> = Transform::from(parent_local).to_matrix();
        Transform::from_matrix(local * inverse).into()
    }

    /// Applies explicit world-space placement transforms to selected groups,
    /// entities, and models.
    ///
    /// Returns `true` when at least one transform changed.
    pub(crate) fn set_selected_transforms(&mut self, updates: &[(String, TransformDef)]) -> bool {
        let mut changed = false;
        for (id, world) in updates {
            if !self.selection.contains(id) {
                continue;
            }
            let local = self.local_from_world(id, world);
            if let Some(group) = self
                .scene
                .groups
                .iter_mut()
                .find(|group| group.id.as_deref() == Some(id.as_str()))
            {
                if group.transform != local {
                    group.transform = local;
                    changed = true;
                }
            } else if let Some(entity) = self
                .scene
                .entities
                .iter_mut()
                .find(|entity| entity.id.as_deref() == Some(id.as_str()))
            {
                if entity.transform != local {
                    entity.transform = local;
                    changed = true;
                }
            } else if let Some(index) = self
                .scene
                .models
                .iter()
                .position(|model| model.id.as_deref() == Some(id.as_str()))
            {
                let model_local = self.model_local_from_world(index, world);
                if self.scene.models[index].transform != model_local {
                    self.scene.models[index].transform = model_local;
                    changed = true;
                }
            }
        }
        if changed {
            self.touch();
            self.refresh_diagnostics();
        }
        changed
    }

    /// The selected glTF model entry, if a model is selected.
    pub fn selected_model_entry(&self) -> Option<&ignit_procgeo::scene::SceneModel> {
        let index = self.selected_model()?;
        self.scene.models.get(index)
    }

    /// The selected procedural entity, if an entity is selected.
    pub fn selected_entity_entry(&self) -> Option<&EntityDescriptor> {
        let index = self.selected_entity()?;
        self.scene.entities.get(index)
    }

    /// The selected audio source, if a source is selected.
    pub fn selected_audio_source_entry(&self) -> Option<&SceneAudioSource> {
        let index = self.selected_audio_source()?;
        self.scene.audio_sources.get(index)
    }

    /// The selected audio zone, if a zone is selected.
    pub fn selected_audio_zone_entry(&self) -> Option<&SceneAudioZone> {
        let index = self.selected_audio_zone()?;
        self.scene.audio_zones.get(index)
    }

    /// Appends an audio source, assigning a unique ID when absent and selecting
    /// it. Returns the new source's ID.
    pub fn add_audio_source(&mut self, mut source: SceneAudioSource) -> String {
        let id = match source.id.take() {
            Some(id) if !id.trim().is_empty() && !self.id_in_use(&id) => id,
            _ => self.unique_id("audio_source"),
        };
        source.id = Some(id.clone());
        self.scene.audio_sources.push(source);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    /// Appends an audio zone, assigning a unique ID when absent and selecting
    /// it. Returns the new zone's ID.
    pub fn add_audio_zone(&mut self, mut zone: SceneAudioZone) -> String {
        let id = match zone.id.take() {
            Some(id) if !id.trim().is_empty() && !self.id_in_use(&id) => id,
            _ => self.unique_id("audio_zone"),
        };
        zone.id = Some(id.clone());
        self.scene.audio_zones.push(zone);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    fn id_in_use(&self, id: &str) -> bool {
        let mut ids = HashSet::new();
        collect_ids(&self.scene, &mut ids);
        ids.contains(id)
    }

    /// Replaces or clears the selected procedural entity's sparse PBR
    /// material override as one edit.
    ///
    /// An empty override is stored as `None` so untouched entities keep their
    /// compact serialized form.
    pub fn set_selected_entity_material_override(
        &mut self,
        material: Option<ignit_shader_pbr::PbrMaterialOverride>,
    ) -> Result<(), String> {
        let Some(index) = self.selected_entity() else {
            return Err("no scene entity selected".to_string());
        };
        self.scene.entities[index].material_override =
            material.filter(|material| !material.is_empty());
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    /// Replaces or clears the material override for one imported model part.
    pub fn set_selected_model_material_override(
        &mut self,
        part: u32,
        slot: u32,
        material: Option<ignit_shader_pbr::PbrMaterialOverride>,
    ) -> Result<(), String> {
        let Some(index) = self.selected_model() else {
            return Err("no model selected".to_string());
        };
        let model = &mut self.scene.models[index];
        let position = model
            .material_overrides
            .iter()
            .position(|entry| entry.part == part && entry.slot == slot);
        match (position, material) {
            (Some(position), Some(material)) => {
                model.material_overrides[position].material = material;
            }
            (Some(position), None) => {
                model.material_overrides.remove(position);
            }
            (None, Some(material)) => {
                model
                    .material_overrides
                    .push(ignit_procgeo::scene::SceneModelMaterialOverride {
                        part,
                        slot,
                        material,
                    });
            }
            (None, None) => return Ok(()),
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    /// Replaces the selected model's placement transform as one edit.
    pub fn set_selected_model_transform(&mut self, transform: TransformDef) -> Result<(), String> {
        let Some(index) = self.selected_model() else {
            return Err("no model selected".to_string());
        };
        self.scene.models[index].transform = transform;
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    /// Replaces the selected model's non-destructive import adjustments as one
    /// edit, leaving its scene placement transform untouched.
    pub fn set_selected_model_import_adjustments(
        &mut self,
        adjustments: TransformDef,
    ) -> Result<(), String> {
        let Some(index) = self.selected_model() else {
            return Err("no model selected".to_string());
        };
        self.scene.models[index].import_adjustments = adjustments;
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    /// Adds a validated glTF placement with explicit scene placement and
    /// import adjustments.
    pub fn add_model_imported(
        &mut self,
        path: &str,
        transform: TransformDef,
        import_adjustments: TransformDef,
    ) -> Result<String, String> {
        let id = self.add_model_placement(path, transform)?;
        if let Some(index) = self.selected_model() {
            self.scene.models[index].import_adjustments = import_adjustments;
            self.touch();
        }
        Ok(id)
    }

    /// Adds a glTF model placement with an explicit placement transform and
    /// selects it.
    ///
    /// Returns the new model's generated ID. Callers normally validate the
    /// asset with [`crate::preview::inspect_model`] first and report import
    /// errors before mutating the document.
    pub fn add_model_placement(
        &mut self,
        path: &str,
        transform: TransformDef,
    ) -> Result<String, String> {
        let path = path.trim();
        if path.is_empty() {
            return Err("model path cannot be empty".to_string());
        }
        let id = self.unique_id("model");
        let label = Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("Model")
            .to_string();
        self.scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some(id.clone()),
            label: Some(label),
            path: path.to_string(),
            transform,
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(id)
    }

    /// Adds a glTF model placement by asset path using the identity transform
    /// and selects it.
    pub fn add_model_from_path(&mut self, path: &str) -> Result<String, String> {
        self.add_model_placement(path, TransformDef::default())
    }

    /// Adds a procedural shape entity with its own new scene material entry.
    ///
    /// The material is inserted under a unique name so shared scene materials
    /// are never mutated by the add/import dialog. `material_override` stores
    /// any edited PBR channel values on the entity, and the new entity is
    /// selected for immediate editing.
    pub fn add_procedural_entity(
        &mut self,
        label: impl Into<String>,
        shape: SceneShape,
        material: SceneMaterial,
        material_override: Option<ignit_shader_pbr::PbrMaterialOverride>,
        transform: TransformDef,
    ) -> String {
        let id = self.unique_id("shape");
        let label = label.into();
        let label = if label.trim().is_empty() {
            "Shape".to_string()
        } else {
            label
        };
        let material_name = self.unique_material_name("material");
        self.scene.materials.insert(material_name.clone(), material);
        self.scene.entities.push(EntityDescriptor {
            physics: None,
            id: Some(id.clone()),
            label: Some(label),
            shape,
            material: material_name,
            transform,
            material_override: material_override.filter(|override_| !override_.is_empty()),
        });
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    /// Adds a procedural shape entity at a world transform, optionally
    /// parented under an existing group.
    pub fn add_procedural_entity_in_parent(
        &mut self,
        label: impl Into<String>,
        shape: SceneShape,
        material: SceneMaterial,
        material_override: Option<ignit_shader_pbr::PbrMaterialOverride>,
        world_transform: TransformDef,
        parent: Option<&str>,
    ) -> Result<String, String> {
        if let Some(parent) = parent
            && !self
                .scene
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(parent))
        {
            return Err(format!("parent group '{parent}' does not exist"));
        }
        let local = parent
            .and_then(|parent| self.scene.world_transform(parent))
            .map(|parent_world| local_transform_between(&parent_world, &world_transform))
            .unwrap_or(world_transform);
        let id = self.add_procedural_entity(label, shape, material, material_override, local);
        if let Some(parent) = parent {
            self.scene.set_parent(&id, Some(parent))?;
            self.refresh_diagnostics();
        }
        Ok(id)
    }

    fn unique_material_name(&self, base: &str) -> String {
        if !self.scene.materials.contains_key(base) {
            return base.to_string();
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !self.scene.materials.contains_key(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    /// The entity descriptor at `index`, if it exists.
    pub fn entity(&self, index: usize) -> Option<&EntityDescriptor> {
        self.scene.entities.get(index)
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.dirty = true;
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics.clear();
        if let Err(error) = validate_scene_layers_owned(&self.layers, self.path.as_deref()) {
            self.diagnostics.push(Diagnostic::error(error));
        }
        if let Err(error) = self.scene.validate_hierarchy() {
            self.diagnostics.push(Diagnostic::error(error));
        }
        let mut ids = HashSet::new();
        for group in &self.scene.groups {
            if let Some(id) = &group.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
        }
        for entity in &self.scene.entities {
            if let Some(id) = &entity.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
            if !self.scene.materials.contains_key(&entity.material) {
                self.diagnostics.push(Diagnostic::warning(format!(
                    "entity material '{}' is not defined",
                    entity.material
                )));
            }
        }
        for light in &self.scene.lights {
            if let Some(id) = &light.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
        }
        for model in &self.scene.models {
            if let Some(id) = &model.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
        }
        for source in &self.scene.audio_sources {
            if let Some(id) = &source.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
            if source.clip.trim().is_empty() {
                self.diagnostics.push(Diagnostic::warning(format!(
                    "audio source '{}' has no clip",
                    source.id.as_deref().unwrap_or_default()
                )));
            }
        }
        for zone in &self.scene.audio_zones {
            if let Some(id) = &zone.id
                && !ids.insert(id.clone())
            {
                self.diagnostics
                    .push(Diagnostic::error(format!("duplicate scene ID '{id}'")));
            }
            if zone
                .trigger
                .as_ref()
                .is_some_and(|trigger| trigger.clip.trim().is_empty())
            {
                self.diagnostics.push(Diagnostic::warning(format!(
                    "audio zone '{}' trigger has no clip",
                    zone.id.as_deref().unwrap_or_default()
                )));
            }
        }
    }

    fn unique_id(&self, base: &str) -> String {
        let mut ids = HashSet::new();
        collect_ids(&self.scene, &mut ids);
        if !ids.contains(base) {
            return base.to_string();
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !ids.contains(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }
}

fn hierarchy_node_exists(scene: &SceneBuilder, id: &str) -> bool {
    scene
        .groups
        .iter()
        .any(|group| group.id.as_deref() == Some(id))
        || scene
            .entities
            .iter()
            .any(|entity| entity.id.as_deref() == Some(id))
        || scene
            .models
            .iter()
            .any(|model| model.id.as_deref() == Some(id))
}

fn node_world_transform(scene: &SceneBuilder, id: &str) -> Option<TransformDef> {
    if scene
        .groups
        .iter()
        .any(|group| group.id.as_deref() == Some(id))
        || scene
            .entities
            .iter()
            .any(|entity| entity.id.as_deref() == Some(id))
    {
        return scene.world_transform(id);
    }
    scene
        .models
        .iter()
        .find(|model| model.id.as_deref() == Some(id))
        .map(|model| scene.model_world_transform(model))
}

fn local_transform_between(parent: &TransformDef, world: &TransformDef) -> TransformDef {
    let parent_matrix: Matrix4<f32> = Transform::from(parent.clone()).to_matrix();
    let Some(inverse) = parent_matrix.invert() else {
        return world.clone();
    };
    let world_matrix: Matrix4<f32> = Transform::from(world.clone()).to_matrix();
    Transform::from_matrix(inverse * world_matrix).into()
}

fn model_stored_from_effective(model: &SceneModel, effective: &TransformDef) -> TransformDef {
    if model.import_adjustments.is_identity() {
        return effective.clone();
    }
    let adjustments: Matrix4<f32> = Transform::from(model.import_adjustments.clone()).to_matrix();
    let Some(inverse) = adjustments.invert() else {
        return effective.clone();
    };
    let local: Matrix4<f32> = Transform::from(effective.clone()).to_matrix();
    Transform::from_matrix(local * inverse).into()
}

fn set_node_effective_local(
    scene: &mut SceneBuilder,
    id: &str,
    local: &TransformDef,
) -> Result<(), String> {
    if let Some(group) = scene
        .groups
        .iter_mut()
        .find(|group| group.id.as_deref() == Some(id))
    {
        group.transform = local.clone();
        return Ok(());
    }
    if let Some(entity) = scene
        .entities
        .iter_mut()
        .find(|entity| entity.id.as_deref() == Some(id))
    {
        entity.transform = local.clone();
        return Ok(());
    }
    if let Some(model) = scene
        .models
        .iter_mut()
        .find(|model| model.id.as_deref() == Some(id))
    {
        let stored = model_stored_from_effective(model, local);
        model.transform = stored;
        return Ok(());
    }
    Err(format!("scene node '{id}' does not exist"))
}

fn has_ancestor_in(scene: &SceneBuilder, id: &str, selected: &HashSet<String>) -> bool {
    let mut current = scene.parent_of(id).map(str::to_string);
    while let Some(parent) = current {
        if selected.contains(&parent) {
            return true;
        }
        current = scene.parent_of(&parent).map(str::to_string);
    }
    false
}

fn hierarchy_depth(scene: &SceneBuilder, id: &str) -> usize {
    let mut depth = 0;
    let mut current = scene.parent_of(id).map(str::to_string);
    while let Some(parent) = current {
        depth += 1;
        current = scene.parent_of(&parent).map(str::to_string);
        if depth > scene.groups.len() + scene.entities.len() + scene.models.len() {
            break;
        }
    }
    depth
}

fn push_hierarchy_node(
    items: &mut Vec<OutlinerItem>,
    scene: &SceneBuilder,
    id: &str,
    depth: usize,
    visited: &mut HashSet<String>,
) {
    if !visited.insert(id.to_string()) {
        return;
    }
    let text = if let Some(group) = scene
        .groups
        .iter()
        .find(|group| group.id.as_deref() == Some(id))
    {
        let label = group
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(id);
        format!("[group] {id} · {label}")
    } else if let Some(entity) = scene
        .entities
        .iter()
        .find(|entity| entity.id.as_deref() == Some(id))
    {
        let label = entity
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(id);
        format!("{id} · {label}")
    } else if let Some(model) = scene
        .models
        .iter()
        .find(|model| model.id.as_deref() == Some(id))
    {
        let label = model
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(id);
        format!("[model] {id} · {label}")
    } else {
        return;
    };
    items.push(OutlinerItem::new(id, text, depth));
    let children: Vec<String> = scene
        .children_of(id)
        .into_iter()
        .map(str::to_string)
        .collect();
    for child in children {
        push_hierarchy_node(items, scene, &child, depth + 1, visited);
    }
}

fn collect_ids(scene: &SceneBuilder, ids: &mut HashSet<String>) {
    for group in &scene.groups {
        if let Some(id) = &group.id {
            ids.insert(id.clone());
        }
    }
    for entity in &scene.entities {
        if let Some(id) = &entity.id {
            ids.insert(id.clone());
        }
    }
    for light in &scene.lights {
        if let Some(id) = &light.id {
            ids.insert(id.clone());
        }
    }
    for model in &scene.models {
        if let Some(id) = &model.id {
            ids.insert(id.clone());
        }
    }
    for source in &scene.audio_sources {
        if let Some(id) = &source.id {
            ids.insert(id.clone());
        }
    }
    for zone in &scene.audio_zones {
        if let Some(id) = &zone.id {
            ids.insert(id.clone());
        }
    }
    if let Some(camera) = &scene.camera
        && let Some(id) = &camera.id
    {
        ids.insert(id.clone());
    }
}

fn ensure_ids(scene: &mut SceneBuilder) {
    let mut ids = HashSet::new();
    for (index, group) in scene.groups.iter_mut().enumerate() {
        if group.id.as_deref().is_none_or(str::is_empty) {
            group.id = Some(unique_entity_id(&mut ids, &format!("group_{index}")));
        } else if let Some(id) = &group.id
            && !ids.insert(id.clone())
        {
            group.id = Some(unique_entity_id(&mut ids, &format!("group_{index}")));
        }
    }
    for (index, entity) in scene.entities.iter_mut().enumerate() {
        if entity.id.as_deref().is_none_or(str::is_empty) {
            entity.id = Some(unique_entity_id(&mut ids, &format!("entity_{index}")));
        } else if let Some(id) = &entity.id
            && !ids.insert(id.clone())
        {
            entity.id = Some(unique_entity_id(&mut ids, &format!("entity_{index}")));
        }
    }
    for (index, light) in scene.lights.iter_mut().enumerate() {
        if light.id.as_deref().is_none_or(str::is_empty) {
            light.id = Some(unique_entity_id(&mut ids, &format!("light_{index}")));
        } else if let Some(id) = &light.id
            && !ids.insert(id.clone())
        {
            light.id = Some(unique_entity_id(&mut ids, &format!("light_{index}")));
        }
    }
    for (index, model) in scene.models.iter_mut().enumerate() {
        if model.id.as_deref().is_none_or(str::is_empty) {
            model.id = Some(unique_entity_id(&mut ids, &format!("model_{index}")));
        } else if let Some(id) = &model.id
            && !ids.insert(id.clone())
        {
            model.id = Some(unique_entity_id(&mut ids, &format!("model_{index}")));
        }
    }
    for (index, source) in scene.audio_sources.iter_mut().enumerate() {
        if source.id.as_deref().is_none_or(str::is_empty) {
            source.id = Some(unique_entity_id(&mut ids, &format!("audio_source_{index}")));
        } else if let Some(id) = &source.id
            && !ids.insert(id.clone())
        {
            source.id = Some(unique_entity_id(&mut ids, &format!("audio_source_{index}")));
        }
    }
    for (index, zone) in scene.audio_zones.iter_mut().enumerate() {
        if zone.id.as_deref().is_none_or(str::is_empty) {
            zone.id = Some(unique_entity_id(&mut ids, &format!("audio_zone_{index}")));
        } else if let Some(id) = &zone.id
            && !ids.insert(id.clone())
        {
            zone.id = Some(unique_entity_id(&mut ids, &format!("audio_zone_{index}")));
        }
    }
    if let Some(camera) = &mut scene.camera
        && camera.id.as_deref().is_none_or(str::is_empty)
    {
        camera.id = Some(unique_entity_id(&mut ids, "__scene_camera"));
    }
}

fn unique_entity_id(ids: &mut HashSet<String>, base: &str) -> String {
    if !ids.contains(base) {
        ids.insert(base.to_string());
        return base.to_string();
    }
    for index in 2.. {
        let candidate = format!("{base}_{index}");
        if !ids.contains(&candidate) {
            ids.insert(candidate.clone());
            return candidate;
        }
    }
    unreachable!()
}

fn validate_scene_layers_owned(
    layers_list: &[SceneLayer],
    owner_path: Option<&str>,
) -> Result<(), String> {
    ignit_scene_document::validate_scene_layers(layers_list, owner_path)
        .map_err(|error| error.to_string())
}

impl EditorDocument for SceneEditorDocument {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn kind(&self) -> &'static str {
        "scene"
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::new(SceneSnapshot {
            scene: self.scene.clone(),
            layers: self.layers.clone(),
            selection: self.selection.clone(),
            revision: self.revision,
            dirty: self.dirty,
            diagnostics: self.diagnostics.clone(),
        })
    }

    fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
        let snapshot = snapshot
            .get::<SceneSnapshot>()
            .ok_or("snapshot does not belong to a scene document")?;
        self.scene = snapshot.scene;
        self.layers = snapshot.layers;
        self.selection = snapshot.selection;
        self.revision = snapshot.revision;
        self.dirty = snapshot.dirty;
        self.diagnostics = snapshot.diagnostics;
        Ok(())
    }

    fn state_revision(&self) -> u64 {
        self.revision
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_saved(&mut self) {
        self.dirty = false;
    }

    fn save_to(&mut self, path: &str) -> Result<(), String> {
        ensure_ids(&mut self.scene);
        let format = DocumentFormat::from_path(path);
        let canonical = if let Some(overlay) = self.to_overlay()? {
            overlay
                .to_source(format)
                .map_err(|error| error.to_string())?
        } else {
            self.to_source(format)?
        };
        ignit_editor::atomic_write(Path::new(path), &canonical).map_err(|error| {
            let message = format!("saving '{path}' failed: {error}");
            self.diagnostics.push(Diagnostic::error(message.clone()));
            message
        })?;
        self.set_path(path);
        self.refresh_diagnostics();
        Ok(())
    }

    fn outliner(&self) -> Vec<OutlinerItem> {
        let mut items = Vec::new();
        let mut visited = HashSet::new();
        for group in &self.scene.groups {
            let Some(id) = group.id.as_deref() else {
                continue;
            };
            if self
                .scene
                .parent_of(id)
                .is_some_and(|parent| self.scene.node_exists(parent))
            {
                continue;
            }
            push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
        }
        for entity in &self.scene.entities {
            let Some(id) = entity.id.as_deref() else {
                continue;
            };
            if self
                .scene
                .parent_of(id)
                .is_some_and(|parent| self.scene.node_exists(parent))
            {
                continue;
            }
            push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
        }
        for model in &self.scene.models {
            let Some(id) = model.id.as_deref() else {
                continue;
            };
            if self
                .scene
                .parent_of(id)
                .is_some_and(|parent| self.scene.node_exists(parent))
            {
                continue;
            }
            push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
        }
        // Malformed relationships can leave nodes unreachable from a root;
        // keep them visible at depth zero so diagnostics can point at them.
        for group in &self.scene.groups {
            if let Some(id) = group.id.as_deref()
                && !visited.contains(id)
            {
                push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
            }
        }
        for entity in &self.scene.entities {
            if let Some(id) = entity.id.as_deref()
                && !visited.contains(id)
            {
                push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
            }
        }
        for model in &self.scene.models {
            if let Some(id) = model.id.as_deref()
                && !visited.contains(id)
            {
                push_hierarchy_node(&mut items, &self.scene, id, 0, &mut visited);
            }
        }
        if let Some(last) = items.last_mut() {
            last.is_last = self.scene.lights.is_empty()
                && self.scene.audio_sources.is_empty()
                && self.scene.audio_zones.is_empty()
                && self.scene.camera.is_none()
                && self.scene.environment.is_none();
        }
        for (index, light) in self.scene.lights.iter().enumerate() {
            let id = light.id.as_deref().unwrap_or("light");
            let label = light.label.as_deref().unwrap_or(id);
            let mut item = OutlinerItem::new(id, format!("[light] {label}"), 0);
            item.is_last = self.scene.audio_sources.is_empty()
                && self.scene.audio_zones.is_empty()
                && self.scene.camera.is_none()
                && self.scene.environment.is_none()
                && index + 1 == self.scene.lights.len();
            items.push(item);
        }
        for (index, source) in self.scene.audio_sources.iter().enumerate() {
            let id = source.id.as_deref().unwrap_or("audio_source");
            let label = source
                .label
                .as_deref()
                .filter(|label| !label.is_empty())
                .unwrap_or(id);
            let mut item = OutlinerItem::new(id, format!("[audio] {id} · {label}"), 0);
            item.is_last = self.scene.audio_zones.is_empty()
                && self.scene.camera.is_none()
                && self.scene.environment.is_none()
                && index + 1 == self.scene.audio_sources.len();
            items.push(item);
        }
        for (index, zone) in self.scene.audio_zones.iter().enumerate() {
            let id = zone.id.as_deref().unwrap_or("audio_zone");
            let label = zone
                .label
                .as_deref()
                .filter(|label| !label.is_empty())
                .unwrap_or(id);
            let mut item = OutlinerItem::new(id, format!("[audio zone] {id} · {label}"), 0);
            item.is_last = self.scene.camera.is_none()
                && self.scene.environment.is_none()
                && index + 1 == self.scene.audio_zones.len();
            items.push(item);
        }
        if let Some(camera) = &self.scene.camera {
            let label = camera.label.as_deref().unwrap_or("Scene camera");
            let id = camera.id.as_deref().unwrap_or("__scene_camera");
            let mut item = OutlinerItem::new(id, format!("[camera] {label}"), 0);
            item.is_last = self.scene.environment.is_none();
            items.push(item);
        }
        if let Some(_environment) = &self.scene.environment {
            let mut item = OutlinerItem::new("__scene_environment", "[environment]", 0);
            item.is_last = true;
            items.push(item);
        }
        if !self.layers.is_empty() {
            layers::link_appended_layers(&mut items);
            items.extend(layers::outliner_items(&self.layers));
        }
        items
    }

    fn selection(&self) -> Selection {
        self.selection.clone()
    }

    fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
    }

    fn properties(&self) -> Vec<PropertyDescriptor> {
        let mut properties = Vec::new();
        if let Some(selection) = self.selection.primary()
            && let Some(layer) = layers::selected_layer(&self.layers, selection)
        {
            return layers::properties(layer);
        }
        if let Some(index) = self.selected_entity() {
            self.entity_properties(index, &mut properties);
        } else if let Some(index) = self.selected_model() {
            self.model_properties(index, &mut properties);
        } else if let Some(index) = self.selected_group() {
            self.group_properties(index, &mut properties);
        } else if let Some(index) = self.selected_light() {
            self.light_properties(index, &mut properties);
        } else if let Some(index) = self.selected_audio_source() {
            self.audio_source_properties(index, &mut properties);
        } else if let Some(index) = self.selected_audio_zone() {
            self.audio_zone_properties(index, &mut properties);
        } else if self.is_camera_selected() {
            self.camera_properties(&mut properties);
        } else if self.is_environment_selected() {
            self.environment_properties(&mut properties);
        }
        properties
    }

    fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        if let Some(selection) = self.selection.primary().map(str::to_string) {
            let renamed_id =
                (id == "layer.id").then(|| value.text().unwrap_or_default().trim().to_string());
            if layers::set_property(&mut self.layers, &selection, id, &value)? {
                if let Some(new_id) = renamed_id {
                    self.selection = Selection::single(layers::layer_selection_id(&new_id));
                }
                self.touch();
                self.refresh_diagnostics();
                return Ok(());
            }
        }
        let handled = if is_shared_transform_property(id) {
            self.set_selected_transform_property(id, &value)?
        } else {
            self.set_entity_property(id, &value)?
                || self.set_model_property(id, &value)?
                || self.set_group_property(id, &value)?
                || self.set_light_property(id, &value)?
                || self.set_audio_source_property(id, &value)?
                || self.set_audio_zone_property(id, &value)?
                || self.set_camera_property(id, &value)?
                || self.set_environment_property(id, &value)?
        };
        if !handled {
            return Err(format!("unknown scene property '{id}'"));
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn command(&mut self, command: EditorCommand) -> Result<(), String> {
        match command {
            EditorCommand::AddItem | EditorCommand::AddSibling => {
                let id = self.unique_id("entity");
                let material = self
                    .scene
                    .materials
                    .keys()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| "default".to_string());
                if !self.scene.materials.contains_key(&material) {
                    self.scene.materials.insert(
                        material.clone(),
                        SceneMaterial::Color {
                            albedo: [0.7, 0.7, 0.7, 1.0],
                            metallic: 0.0,
                            roughness: 0.5,
                        },
                    );
                }
                self.scene.entities.push(EntityDescriptor {
                    physics: None,
                    id: Some(id.clone()),
                    label: Some("New entity".to_string()),
                    shape: SceneShape::Box {
                        size: [1.0, 1.0, 1.0],
                    },
                    material,
                    transform: TransformDef::default(),
                    material_override: None,
                });
                self.selection = Selection::single(id);
            }
            EditorCommand::RemoveSelection => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && layers::remove_selected(&mut self.layers, &selection)
                {
                    self.selection = Selection::none();
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let selected: HashSet<String> = self.selection.ids().iter().cloned().collect();
                if selected.is_empty() {
                    return Err("nothing selected".to_string());
                }
                let mut removed = false;
                self.scene.groups.retain(|group| {
                    if group.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                self.scene.entities.retain(|entity| {
                    if entity.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                self.scene.models.retain(|model| {
                    if model.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                self.scene.lights.retain(|light| {
                    if light.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                self.scene.audio_sources.retain(|source| {
                    if source.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                self.scene.audio_zones.retain(|zone| {
                    if zone.id.as_deref().is_some_and(|id| selected.contains(id)) {
                        removed = true;
                        false
                    } else {
                        true
                    }
                });
                if self
                    .scene
                    .camera
                    .as_ref()
                    .and_then(|camera| camera.id.as_deref())
                    .is_some_and(|id| selected.contains(id))
                {
                    self.scene.camera = None;
                    removed = true;
                }
                if self.scene.environment.is_some() && selected.contains("__scene_environment") {
                    self.scene.environment = None;
                    removed = true;
                }
                let parents = std::mem::take(&mut self.scene.parents);
                self.scene.parents = parents
                    .into_iter()
                    .filter(|relationship| {
                        !selected.contains(&relationship.child)
                            && !selected.contains(&relationship.parent)
                            && self.scene.node_exists(&relationship.child)
                            && self.scene.node_exists(&relationship.parent)
                    })
                    .collect();
                if !removed {
                    return Err("nothing selected".to_string());
                }
                self.selection = Selection::none();
            }
            EditorCommand::DuplicateSelection => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && let Some(duplicate) = layers::duplicate(&mut self.layers, &selection)
                {
                    self.selection = Selection::single(duplicate);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let selected: Vec<String> = self.selection.ids().to_vec();
                let mut new_ids = Vec::new();
                for id in selected {
                    if let Some(index) = self
                        .scene
                        .groups
                        .iter()
                        .position(|group| group.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.groups[index].clone();
                        let new_id = self.unique_id("group");
                        copy.id = Some(new_id.clone());
                        self.scene.groups.insert(index + 1, copy);
                        new_ids.push(new_id);
                    } else if let Some(index) = self
                        .scene
                        .entities
                        .iter()
                        .position(|entity| entity.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.entities[index].clone();
                        let new_id = self.unique_id("entity");
                        copy.id = Some(new_id.clone());
                        self.scene.entities.insert(index + 1, copy);
                        new_ids.push(new_id);
                    } else if let Some(index) = self
                        .scene
                        .models
                        .iter()
                        .position(|model| model.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.models[index].clone();
                        let new_id = self.unique_id("model");
                        copy.id = Some(new_id.clone());
                        self.scene.models.insert(index + 1, copy);
                        new_ids.push(new_id);
                    } else if let Some(index) = self
                        .scene
                        .lights
                        .iter()
                        .position(|light| light.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.lights[index].clone();
                        let new_id = self.unique_id("light");
                        copy.id = Some(new_id.clone());
                        self.scene.lights.insert(index + 1, copy);
                        new_ids.push(new_id);
                    } else if let Some(index) = self
                        .scene
                        .audio_sources
                        .iter()
                        .position(|source| source.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.audio_sources[index].clone();
                        let new_id = self.unique_id("audio_source");
                        copy.id = Some(new_id.clone());
                        self.scene.audio_sources.insert(index + 1, copy);
                        new_ids.push(new_id);
                    } else if let Some(index) = self
                        .scene
                        .audio_zones
                        .iter()
                        .position(|zone| zone.id.as_deref() == Some(id.as_str()))
                    {
                        let mut copy = self.scene.audio_zones[index].clone();
                        let new_id = self.unique_id("audio_zone");
                        copy.id = Some(new_id.clone());
                        self.scene.audio_zones.insert(index + 1, copy);
                        new_ids.push(new_id);
                    }
                }
                if new_ids.is_empty() {
                    return Err("nothing duplicable selected".to_string());
                }
                self.selection = Selection::multiple(new_ids);
            }
            EditorCommand::MoveUp | EditorCommand::MoveDown => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && layers::parse_layer_selection_id(&selection).is_some()
                {
                    let delta = if command == EditorCommand::MoveUp {
                        -1
                    } else {
                        1
                    };
                    layers::move_selected(&mut self.layers, &selection, delta);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                if let Some(index) = self.selected_group() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.groups.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.groups.swap(index, target);
                    }
                } else if let Some(index) = self.selected_entity() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.entities.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.entities.swap(index, target);
                    }
                } else if let Some(index) = self.selected_model() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.models.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.models.swap(index, target);
                    }
                } else if let Some(index) = self.selected_light() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.lights.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.lights.swap(index, target);
                    }
                } else if let Some(index) = self.selected_audio_source() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.audio_sources.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.audio_sources.swap(index, target);
                    }
                } else if let Some(index) = self.selected_audio_zone() {
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < self.scene.audio_zones.len()).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene.audio_zones.swap(index, target);
                    }
                }
            }
            EditorCommand::ReparentOut => {}
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }
}

impl SceneEditorDocument {
    fn set_selected_transform_property(
        &mut self,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        let entity_indices = self.selected_entity_indices();
        let model_indices = self.selected_model_indices();
        let group_indices: Vec<usize> = self
            .selection
            .ids()
            .iter()
            .filter_map(|id| {
                self.scene
                    .groups
                    .iter()
                    .position(|group| group.id.as_deref() == Some(id.as_str()))
            })
            .collect();
        let mut handled = false;
        for index in entity_indices {
            if set_transform_property(&mut self.scene.entities[index].transform, id, value)? {
                handled = true;
            }
        }
        for index in model_indices {
            if set_transform_property(&mut self.scene.models[index].transform, id, value)? {
                handled = true;
            }
        }
        for index in group_indices {
            if set_transform_property(&mut self.scene.groups[index].transform, id, value)? {
                handled = true;
            }
        }
        Ok(handled)
    }

    fn group_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let group = &self.scene.groups[index];
        let id = group.id.clone().unwrap_or_default();
        out.push(text("scene.id", "ID", "Identity", id.clone()));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            group.label.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.parent",
            "Parent",
            "Hierarchy",
            self.scene.parent_of(&id).unwrap_or_default().to_string(),
        ));
        push_transform_properties(&group.transform, out);
    }

    fn entity_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let entity = &self.scene.entities[index];
        let id = entity.id.clone().unwrap_or_default();
        out.push(text("scene.id", "ID", "Identity", id.clone()));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            entity.label.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.material",
            "Material",
            "Identity",
            entity.material.clone(),
        ));
        out.push(text(
            "scene.parent",
            "Parent",
            "Hierarchy",
            self.scene.parent_of(&id).unwrap_or_default().to_string(),
        ));

        out.push(PropertyDescriptor::new(
            "scene.shape.kind",
            "Shape",
            "Shape",
            PropertyValue::Choice(shape_kind(&entity.shape).to_string()),
            PropertyKind::choice(shape_kinds()),
        ));
        out.extend(shape_properties(&entity.shape));

        let t = &entity.transform;
        for (axis, value) in ["x", "y", "z"].iter().zip(t.position) {
            out.push(number(
                format!("scene.position.{axis}"),
                axis.to_uppercase(),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"]
            .iter()
            .zip(quaternion_to_euler_degrees(t.rotation))
        {
            out.push(number(
                format!("scene.rotation_euler.{axis}"),
                format!("R{axis}"),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"].iter().zip(t.scale) {
            out.push(number(
                format!("scene.scale.{axis}"),
                format!("S{axis}"),
                "Transform",
                value as f64,
            ));
        }

        if let Some(SceneMaterial::Color {
            albedo,
            metallic,
            roughness,
        }) = self.scene.materials.get(&entity.material)
        {
            out.push(PropertyDescriptor::new(
                "scene.material.albedo",
                "Albedo",
                "Material",
                PropertyValue::Color(*albedo),
                PropertyKind::Color,
            ));
            out.push(bounded_number(
                "scene.material.metallic",
                "Metallic",
                "Material",
                *metallic as f64,
                0.0,
                1.0,
                0.05,
            ));
            out.push(bounded_number(
                "scene.material.roughness",
                "Roughness",
                "Material",
                *roughness as f64,
                0.0,
                1.0,
                0.05,
            ));
        }
    }

    fn model_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let model = &self.scene.models[index];
        out.push(text(
            "scene.id",
            "ID",
            "Identity",
            model.id.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            model.label.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.model.path",
            "Path",
            "Identity",
            model.path.clone(),
        ));
        out.push(text(
            "scene.parent",
            "Parent",
            "Hierarchy",
            model
                .id
                .as_deref()
                .and_then(|id| self.scene.parent_of(id))
                .unwrap_or_default()
                .to_string(),
        ));
        let t = &model.transform;
        for (axis, value) in ["x", "y", "z"].iter().zip(t.position) {
            out.push(number(
                format!("scene.position.{axis}"),
                axis.to_uppercase(),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"]
            .iter()
            .zip(quaternion_to_euler_degrees(t.rotation))
        {
            out.push(number(
                format!("scene.rotation_euler.{axis}"),
                format!("R{axis}"),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"].iter().zip(t.scale) {
            out.push(number(
                format!("scene.scale.{axis}"),
                format!("S{axis}"),
                "Transform",
                value as f64,
            ));
        }
    }

    fn light_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let light = &self.scene.lights[index];
        out.push(text(
            "scene.id",
            "ID",
            "Identity",
            light.id.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            light.label.clone().unwrap_or_default(),
        ));
        out.push(PropertyDescriptor::new(
            "scene.light.kind",
            "Type",
            "Light",
            PropertyValue::Choice(light_kind_name(light.kind).to_string()),
            PropertyKind::choice(["Point", "Directional", "Spot"]),
        ));
        out.push(PropertyDescriptor::new(
            "scene.light.color",
            "Color",
            "Light",
            PropertyValue::Color([light.color[0], light.color[1], light.color[2], 1.0]),
            PropertyKind::Color,
        ));
        out.push(number(
            "scene.light.intensity",
            "Intensity",
            "Light",
            light.intensity as f64,
        ));
        for (axis, value) in ["x", "y", "z"].iter().zip(light.position) {
            out.push(number(
                format!("scene.light.position.{axis}"),
                format!("P{axis}"),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"].iter().zip(light.direction) {
            out.push(number(
                format!("scene.light.direction.{axis}"),
                format!("D{axis}"),
                "Transform",
                value as f64,
            ));
        }
        out.push(number(
            "scene.light.range",
            "Range",
            "Light",
            light.range as f64,
        ));
        out.push(number(
            "scene.light.inner_cone_angle",
            "Inner cone",
            "Light",
            light.inner_cone_angle as f64,
        ));
        out.push(number(
            "scene.light.outer_cone_angle",
            "Outer cone",
            "Light",
            light.outer_cone_angle as f64,
        ));
    }

    fn audio_source_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let source = &self.scene.audio_sources[index];
        out.push(text(
            "scene.id",
            "ID",
            "Identity",
            source.id.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            source.label.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.audio_source.clip",
            "Clip",
            "Audio",
            source.clip.clone(),
        ));
        out.push(PropertyDescriptor::new(
            "scene.audio_source.bus",
            "Bus",
            "Audio",
            PropertyValue::Choice(source.bus.name().to_string()),
            bus_choice(&source.bus),
        ));
        out.push(bounded_number(
            "scene.audio_source.volume",
            "Volume",
            "Audio",
            source.volume as f64,
            0.0,
            1.0,
            0.05,
        ));
        out.push(number(
            "scene.audio_source.playback_rate",
            "Playback rate",
            "Audio",
            source.playback_rate as f64,
        ));
        out.push(toggle(
            "scene.audio_source.looping",
            "Looping",
            "Audio",
            source.looping,
        ));
        out.push(toggle(
            "scene.audio_source.spatial",
            "Spatial",
            "Audio",
            source.spatial,
        ));
        out.push(PropertyDescriptor::new(
            "scene.audio_source.attenuation",
            "Attenuation",
            "Audio",
            PropertyValue::Choice(attenuation_name(source.attenuation).to_string()),
            PropertyKind::choice(["Linear", "EaseIn", "EaseOut", "None"]),
        ));
        out.push(number(
            "scene.audio_source.min_distance",
            "Min distance",
            "Audio",
            source.min_distance as f64,
        ));
        out.push(number(
            "scene.audio_source.max_distance",
            "Max distance",
            "Audio",
            source.max_distance as f64,
        ));
        out.push(toggle(
            "scene.audio_source.lowpass",
            "Distance lowpass",
            "Audio",
            source.lowpass,
        ));
        out.push(bounded_number(
            "scene.audio_source.spatialization_strength",
            "Panning",
            "Audio",
            source.spatialization_strength as f64,
            0.0,
            1.0,
            0.05,
        ));
        out.push(toggle(
            "scene.audio_source.doppler",
            "Doppler",
            "Audio",
            source.doppler,
        ));
        out.push(number(
            "scene.audio_source.doppler_strength",
            "Doppler strength",
            "Audio",
            source.doppler_strength as f64,
        ));
        out.push(number(
            "scene.audio_source.speed_of_sound",
            "Speed of sound",
            "Audio",
            source.speed_of_sound as f64,
        ));
        out.push(number(
            "scene.audio_source.max_doppler_ratio",
            "Max Doppler ratio",
            "Audio",
            source.max_doppler_ratio as f64,
        ));
        out.push(toggle(
            "scene.audio_source.hrtf.enabled",
            "HRTF",
            "Audio",
            source.hrtf.enabled,
        ));
        out.push(text(
            "scene.audio_source.hrtf.profile",
            "HRTF profile",
            "Audio",
            source.hrtf.profile.clone().unwrap_or_default(),
        ));
        out.push(PropertyDescriptor::new(
            "scene.audio_source.hrtf.quality",
            "HRTF quality",
            "Audio",
            PropertyValue::Choice(hrtf_quality_name(source.hrtf.quality).to_string()),
            PropertyKind::choice(["Low", "Medium", "High"]),
        ));
        out.push(toggle(
            "scene.audio_source.occlusion",
            "Occlusion",
            "Audio",
            source.occlusion,
        ));
        out.push(number(
            "scene.audio_source.occlusion_lowpass",
            "Occlusion lowpass",
            "Audio",
            source.occlusion_lowpass as f64,
        ));
        out.push(bounded_number(
            "scene.audio_source.occlusion_gain",
            "Occlusion gain",
            "Audio",
            source.occlusion_gain as f64,
            0.0,
            1.0,
            0.05,
        ));
        out.push(toggle(
            "scene.audio_source.autoplay",
            "Autoplay",
            "Audio",
            source.autoplay,
        ));
        for (axis, value) in ["x", "y", "z"].iter().zip(source.position) {
            out.push(number(
                format!("scene.audio_source.position.{axis}"),
                format!("P{axis}"),
                "Transform",
                value as f64,
            ));
        }
    }

    fn audio_zone_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let zone = &self.scene.audio_zones[index];
        out.push(text(
            "scene.id",
            "ID",
            "Identity",
            zone.id.clone().unwrap_or_default(),
        ));
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            zone.label.clone().unwrap_or_default(),
        ));
        out.push(PropertyDescriptor::new(
            "scene.audio_zone.shape.kind",
            "Shape",
            "Audio zone",
            PropertyValue::Choice(zone_shape_kind(&zone.shape).to_string()),
            PropertyKind::choice(["Sphere", "Box"]),
        ));
        match &zone.shape {
            SceneAudioZoneShape::Sphere { radius } => {
                out.push(number(
                    "scene.audio_zone.shape.radius",
                    "Radius",
                    "Audio zone",
                    *radius as f64,
                ));
            }
            SceneAudioZoneShape::Box { half_extents } => {
                for (axis, value) in ["x", "y", "z"].iter().zip(half_extents) {
                    out.push(number(
                        format!("scene.audio_zone.shape.half_extents.{axis}"),
                        format!("Half {axis}"),
                        "Audio zone",
                        *value as f64,
                    ));
                }
            }
        }
        out.push(number(
            "scene.audio_zone.priority",
            "Priority",
            "Audio zone",
            zone.priority as f64,
        ));
        out.push(PropertyDescriptor::new(
            "scene.audio_zone.acoustics",
            "Acoustics",
            "Audio zone",
            PropertyValue::Choice(acoustics_name(zone.acoustics).to_string()),
            PropertyKind::choice(["Outdoor", "SmallRoom", "Hall", "Cave", "Muffled"]),
        ));
        out.push(bounded_number(
            "scene.audio_zone.isolation",
            "Isolation",
            "Audio zone",
            zone.isolation as f64,
            0.0,
            1.0,
            0.05,
        ));
        out.push(toggle(
            "scene.audio_zone.audible_outside",
            "Audible outside",
            "Audio zone",
            zone.audible_outside,
        ));
        out.push(toggle(
            "scene.audio_zone.enabled",
            "Enabled",
            "Audio zone",
            zone.enabled,
        ));
        out.push(toggle(
            "scene.audio_zone.trigger.enabled",
            "Trigger",
            "Audio trigger",
            zone.trigger.is_some(),
        ));
        if let Some(trigger) = &zone.trigger {
            out.push(text(
                "scene.audio_zone.trigger.clip",
                "Clip",
                "Audio trigger",
                trigger.clip.clone(),
            ));
            out.push(PropertyDescriptor::new(
                "scene.audio_zone.trigger.bus",
                "Bus",
                "Audio trigger",
                PropertyValue::Choice(trigger.bus.name().to_string()),
                bus_choice(&trigger.bus),
            ));
            out.push(PropertyDescriptor::new(
                "scene.audio_zone.trigger.mode",
                "Mode",
                "Audio trigger",
                PropertyValue::Choice(trigger_mode_name(trigger.mode).to_string()),
                PropertyKind::choice(["Once", "EveryEnter", "LoopWhileInside"]),
            ));
            out.push(bounded_number(
                "scene.audio_zone.trigger.volume",
                "Volume",
                "Audio trigger",
                trigger.volume as f64,
                0.0,
                1.0,
                0.05,
            ));
            out.push(number(
                "scene.audio_zone.trigger.cooldown",
                "Cooldown",
                "Audio trigger",
                trigger.cooldown as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"].iter().zip(zone.position) {
            out.push(number(
                format!("scene.audio_zone.position.{axis}"),
                format!("P{axis}"),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"]
            .iter()
            .zip(quaternion_to_euler_degrees(zone.rotation))
        {
            out.push(number(
                format!("scene.audio_zone.rotation_euler.{axis}"),
                format!("R{axis}"),
                "Transform",
                value as f64,
            ));
        }
    }

    fn camera_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(camera) = &self.scene.camera else {
            return;
        };
        out.push(text(
            "scene.label",
            "Label",
            "Identity",
            camera.label.clone().unwrap_or_default(),
        ));
        for (axis, value) in ["x", "y", "z"].iter().zip(camera.position) {
            out.push(number(
                format!("scene.camera.position.{axis}"),
                format!("P{axis}"),
                "Transform",
                value as f64,
            ));
        }
        for (axis, value) in ["x", "y", "z"]
            .iter()
            .zip(quaternion_to_euler_degrees(camera.rotation))
        {
            out.push(number(
                format!("scene.camera.rotation_euler.{axis}"),
                format!("R{axis}"),
                "Transform",
                value as f64,
            ));
        }
        out.push(number(
            "scene.camera.fovy",
            "FOVY",
            "Camera",
            camera.fovy_degrees as f64,
        ));
        out.push(number(
            "scene.camera.near",
            "Near",
            "Camera",
            camera.near as f64,
        ));
        out.push(number(
            "scene.camera.far",
            "Far",
            "Camera",
            camera.far as f64,
        ));
    }

    fn environment_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(environment) = &self.scene.environment else {
            return;
        };
        out.push(text(
            "scene.environment.sky",
            "Sky",
            "Environment",
            environment.sky.clone().unwrap_or_default(),
        ));
        out.push(PropertyDescriptor::new(
            "scene.environment.ambient",
            "Ambient",
            "Environment",
            PropertyValue::Color([
                environment.ambient[0],
                environment.ambient[1],
                environment.ambient[2],
                1.0,
            ]),
            PropertyKind::Color,
        ));
        out.push(number(
            "scene.environment.intensity",
            "Intensity",
            "Environment",
            environment.intensity as f64,
        ));
        out.push(number(
            "scene.environment.exposure",
            "Exposure",
            "Environment",
            environment.exposure as f64,
        ));
    }

    fn set_entity_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let Some(index) = self.selected_entity() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id)
                && self.scene.entities[index].id.as_deref() != Some(new_id.as_str())
            {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            let old_id = self.scene.entities[index].id.replace(new_id.clone());
            if let Some(old_id) = old_id {
                self.rename_parent_references(&old_id, &new_id);
            }
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.entities[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id == "scene.parent" {
            let entity_id = self.scene.entities[index].id.clone().unwrap_or_default();
            return self.set_parent_property(&entity_id, value);
        }
        if id == "scene.material" {
            let material = value.text().unwrap_or_default().trim().to_string();
            if material.is_empty() {
                return Err("material name cannot be empty".to_string());
            }
            self.scene.entities[index].material = material;
            return Ok(true);
        }
        if id == "scene.shape.kind" {
            let kind = value.text().unwrap_or_default().to_string();
            self.scene.entities[index].shape = default_shape(&kind)?;
            return Ok(true);
        }
        if id.starts_with("scene.shape.") {
            set_shape_property(&mut self.scene.entities[index].shape, id, value)?;
            return Ok(true);
        }
        if set_transform_property(&mut self.scene.entities[index].transform, id, value)? {
            return Ok(true);
        }
        if id.starts_with("scene.material.") {
            let material_name = self.scene.entities[index].material.clone();
            let Some(SceneMaterial::Color {
                albedo,
                metallic,
                roughness,
            }) = self.scene.materials.get_mut(&material_name)
            else {
                return Ok(false);
            };
            match id {
                "scene.material.albedo" => {
                    *albedo = value.color().ok_or("expected a colour")?;
                }
                "scene.material.metallic" => {
                    *metallic = (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
                }
                "scene.material.roughness" => {
                    *roughness =
                        (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
                }
                _ => return Ok(false),
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn set_model_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let Some(index) = self.selected_model() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id) && self.scene.models[index].id.as_deref() != Some(&new_id) {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            let old_id = self.scene.models[index].id.replace(new_id.clone());
            if let Some(old_id) = old_id {
                self.rename_parent_references(&old_id, &new_id);
            }
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.models[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id == "scene.parent" {
            let model_id = self.scene.models[index].id.clone().unwrap_or_default();
            return self.set_parent_property(&model_id, value);
        }
        if id == "scene.model.path" {
            let path = value.text().unwrap_or_default().trim().to_string();
            if path.is_empty() {
                return Err("model path cannot be empty".to_string());
            }
            self.scene.models[index].path = path;
            return Ok(true);
        }
        set_transform_property(&mut self.scene.models[index].transform, id, value)
    }

    fn rename_parent_references(&mut self, old_id: &str, new_id: &str) {
        for relationship in &mut self.scene.parents {
            if relationship.child == old_id {
                relationship.child = new_id.to_string();
            }
            if relationship.parent == old_id {
                relationship.parent = new_id.to_string();
            }
        }
    }

    fn set_parent_property(&mut self, child: &str, value: &PropertyValue) -> Result<bool, String> {
        let parent = value.text().unwrap_or_default().trim().to_string();
        self.scene
            .set_parent(child, (!parent.is_empty()).then_some(parent))?;
        Ok(true)
    }

    fn set_group_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let Some(index) = self.selected_group() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id)
                && self.scene.groups[index].id.as_deref() != Some(new_id.as_str())
            {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            let old_id = self.scene.groups[index].id.replace(new_id.clone());
            if let Some(old_id) = old_id {
                self.rename_parent_references(&old_id, &new_id);
            }
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.groups[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id == "scene.parent" {
            let group_id = self.scene.groups[index].id.clone().unwrap_or_default();
            return self.set_parent_property(&group_id, value);
        }
        set_transform_property(&mut self.scene.groups[index].transform, id, value)
    }

    fn set_light_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let Some(index) = self.selected_light() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id) && self.scene.lights[index].id.as_deref() != Some(&new_id) {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            self.scene.lights[index].id = Some(new_id.clone());
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.lights[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id == "scene.light.kind" {
            let intensity = self.scene.lights[index].intensity;
            self.scene.lights[index].kind = match value.text().unwrap_or_default() {
                "Directional" => SceneLightKind::Directional,
                "Spot" => SceneLightKind::Spot,
                _ => SceneLightKind::Point,
            };
            self.scene.lights[index].intensity = intensity;
            return Ok(true);
        }
        if id == "scene.light.color" {
            let color = value.color().ok_or("expected a colour")?;
            self.scene.lights[index].color = [color[0], color[1], color[2]];
            return Ok(true);
        }
        if id == "scene.light.intensity" {
            self.scene.lights[index].intensity = value.number().ok_or("expected a number")? as f32;
            return Ok(true);
        }
        if id == "scene.light.range" {
            self.scene.lights[index].range = value.number().ok_or("expected a number")? as f32;
            return Ok(true);
        }
        if id == "scene.light.inner_cone_angle" {
            self.scene.lights[index].inner_cone_angle =
                value.number().ok_or("expected a number")? as f32;
            return Ok(true);
        }
        if id == "scene.light.outer_cone_angle" {
            self.scene.lights[index].outer_cone_angle =
                value.number().ok_or("expected a number")? as f32;
            return Ok(true);
        }
        if id.starts_with("scene.light.position.") {
            set_axis3(
                &mut self.scene.lights[index].position,
                id.strip_prefix("scene.light.position.").unwrap_or_default(),
                value,
            )?;
            return Ok(true);
        }
        if id.starts_with("scene.light.direction.") {
            set_axis3(
                &mut self.scene.lights[index].direction,
                id.strip_prefix("scene.light.direction.")
                    .unwrap_or_default(),
                value,
            )?;
            return Ok(true);
        }
        Ok(false)
    }

    fn set_audio_source_property(
        &mut self,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        let Some(index) = self.selected_audio_source() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id)
                && self.scene.audio_sources[index].id.as_deref() != Some(new_id.as_str())
            {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            self.scene.audio_sources[index].id = Some(new_id.clone());
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.audio_sources[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id == "scene.audio_source.clip" {
            let clip = value.text().unwrap_or_default().trim().to_string();
            if clip.is_empty() {
                return Err("audio clip path cannot be empty".to_string());
            }
            self.scene.audio_sources[index].clip = clip;
            return Ok(true);
        }
        let source = &mut self.scene.audio_sources[index];
        match id {
            "scene.audio_source.bus" => {
                source.bus = SceneAudioBus::from_name(value.text().unwrap_or_default());
            }
            "scene.audio_source.volume" => {
                source.volume = (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
            }
            "scene.audio_source.playback_rate" => {
                source.playback_rate = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.looping" => {
                source.looping = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.spatial" => {
                source.spatial = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.attenuation" => {
                source.attenuation = match value.text().unwrap_or_default() {
                    "EaseIn" => ignit_procgeo::scene::SceneAudioAttenuation::EaseIn,
                    "EaseOut" => ignit_procgeo::scene::SceneAudioAttenuation::EaseOut,
                    "None" => ignit_procgeo::scene::SceneAudioAttenuation::None,
                    _ => ignit_procgeo::scene::SceneAudioAttenuation::Linear,
                };
            }
            "scene.audio_source.min_distance" => {
                source.min_distance = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.max_distance" => {
                source.max_distance = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.lowpass" => {
                source.lowpass = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.spatialization_strength" => {
                source.spatialization_strength =
                    (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
            }
            "scene.audio_source.doppler" => {
                source.doppler = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.doppler_strength" => {
                source.doppler_strength = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.speed_of_sound" => {
                source.speed_of_sound = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.max_doppler_ratio" => {
                source.max_doppler_ratio = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.hrtf.enabled" => {
                source.hrtf.enabled = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.hrtf.profile" => {
                let profile = value.text().unwrap_or_default().trim().to_string();
                source.hrtf.profile = (!profile.is_empty()).then_some(profile);
            }
            "scene.audio_source.hrtf.quality" => {
                source.hrtf.quality = match value.text().unwrap_or_default() {
                    "Low" => SceneAudioHrtfQuality::Low,
                    "High" => SceneAudioHrtfQuality::High,
                    _ => SceneAudioHrtfQuality::Medium,
                };
            }
            "scene.audio_source.occlusion" => {
                source.occlusion = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_source.occlusion_lowpass" => {
                source.occlusion_lowpass = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_source.occlusion_gain" => {
                source.occlusion_gain =
                    (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
            }
            "scene.audio_source.autoplay" => {
                source.autoplay = value.bool().ok_or("expected a boolean")?;
            }
            id if id.starts_with("scene.audio_source.position.") => {
                set_axis3(
                    &mut source.position,
                    id.strip_prefix("scene.audio_source.position.")
                        .unwrap_or_default(),
                    value,
                )?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_audio_zone_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let Some(index) = self.selected_audio_zone() else {
            return Ok(false);
        };
        if id == "scene.id" {
            let new_id = value.text().unwrap_or_default().trim().to_string();
            if new_id.is_empty() {
                return Err("scene ID cannot be empty".to_string());
            }
            let mut ids = HashSet::new();
            collect_ids(&self.scene, &mut ids);
            if ids.contains(&new_id)
                && self.scene.audio_zones[index].id.as_deref() != Some(new_id.as_str())
            {
                return Err(format!("duplicate scene ID '{new_id}'"));
            }
            self.scene.audio_zones[index].id = Some(new_id.clone());
            self.selection = Selection::single(new_id);
            return Ok(true);
        }
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            self.scene.audio_zones[index].label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        let zone = &mut self.scene.audio_zones[index];
        if id == "scene.audio_zone.trigger.enabled" {
            let enabled = value.bool().ok_or("expected a boolean")?;
            if enabled && zone.trigger.is_none() {
                zone.trigger = Some(SceneAudioTrigger::default());
            } else if !enabled {
                zone.trigger = None;
            }
            return Ok(true);
        }
        if let Some(trigger_property) = id.strip_prefix("scene.audio_zone.trigger.") {
            let Some(trigger) = zone.trigger.as_mut() else {
                return Ok(false);
            };
            match trigger_property {
                "clip" => {
                    let clip = value.text().unwrap_or_default().trim().to_string();
                    if clip.is_empty() {
                        return Err("audio trigger clip path cannot be empty".to_string());
                    }
                    trigger.clip = clip;
                }
                "bus" => {
                    trigger.bus = SceneAudioBus::from_name(value.text().unwrap_or_default());
                }
                "mode" => {
                    trigger.mode = match value.text().unwrap_or_default() {
                        "EveryEnter" => SceneAudioTriggerMode::EveryEnter,
                        "LoopWhileInside" => SceneAudioTriggerMode::LoopWhileInside,
                        _ => SceneAudioTriggerMode::Once,
                    };
                }
                "volume" => {
                    trigger.volume =
                        (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
                }
                "cooldown" => {
                    trigger.cooldown = value.number().ok_or("expected a number")? as f32;
                }
                _ => return Ok(false),
            }
            return Ok(true);
        }
        if id == "scene.audio_zone.shape.kind" {
            let kind = value.text().unwrap_or_default();
            zone.shape = match kind {
                "Sphere" => {
                    if matches!(zone.shape, SceneAudioZoneShape::Sphere { .. }) {
                        zone.shape.clone()
                    } else {
                        SceneAudioZoneShape::Sphere { radius: 5.0 }
                    }
                }
                "Box" => {
                    if matches!(zone.shape, SceneAudioZoneShape::Box { .. }) {
                        zone.shape.clone()
                    } else {
                        SceneAudioZoneShape::Box {
                            half_extents: [5.0; 3],
                        }
                    }
                }
                other => return Err(format!("unknown audio zone shape '{other}'")),
            };
            return Ok(true);
        }
        match id {
            "scene.audio_zone.shape.radius" => {
                let radius = value.number().ok_or("expected a number")? as f32;
                if let SceneAudioZoneShape::Sphere { radius: current } = &mut zone.shape {
                    *current = radius;
                } else {
                    return Ok(false);
                }
            }
            "scene.audio_zone.shape.half_extents.x" => {
                let SceneAudioZoneShape::Box { half_extents } = &mut zone.shape else {
                    return Ok(false);
                };
                half_extents[0] = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_zone.shape.half_extents.y" => {
                let SceneAudioZoneShape::Box { half_extents } = &mut zone.shape else {
                    return Ok(false);
                };
                half_extents[1] = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_zone.shape.half_extents.z" => {
                let SceneAudioZoneShape::Box { half_extents } = &mut zone.shape else {
                    return Ok(false);
                };
                half_extents[2] = value.number().ok_or("expected a number")? as f32;
            }
            "scene.audio_zone.priority" => {
                zone.priority = value.integer().ok_or("expected an integer")? as i32;
            }
            "scene.audio_zone.acoustics" => {
                zone.acoustics = match value.text().unwrap_or_default() {
                    "Outdoor" => SceneAudioAcoustics::Outdoor,
                    "SmallRoom" => SceneAudioAcoustics::SmallRoom,
                    "Cave" => SceneAudioAcoustics::Cave,
                    "Muffled" => SceneAudioAcoustics::Muffled,
                    _ => SceneAudioAcoustics::Hall,
                };
            }
            "scene.audio_zone.isolation" => {
                zone.isolation =
                    (value.number().ok_or("expected a number")? as f32).clamp(0.0, 1.0);
            }
            "scene.audio_zone.audible_outside" => {
                zone.audible_outside = value.bool().ok_or("expected a boolean")?;
            }
            "scene.audio_zone.enabled" => {
                zone.enabled = value.bool().ok_or("expected a boolean")?;
            }
            id if id.starts_with("scene.audio_zone.position.") => {
                set_axis3(
                    &mut zone.position,
                    id.strip_prefix("scene.audio_zone.position.")
                        .unwrap_or_default(),
                    value,
                )?;
            }
            id if id.starts_with("scene.audio_zone.rotation_euler.") => {
                set_euler_axis(
                    &mut zone.rotation,
                    id.strip_prefix("scene.audio_zone.rotation_euler.")
                        .unwrap_or_default(),
                    value,
                )?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_camera_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        if !self.is_camera_selected() {
            return Ok(false);
        }
        let Some(camera) = &mut self.scene.camera else {
            return Ok(false);
        };
        if id == "scene.label" {
            let label = value.text().unwrap_or_default().trim().to_string();
            camera.label = (!label.is_empty()).then_some(label);
            return Ok(true);
        }
        if id.starts_with("scene.camera.position.") {
            set_axis3(
                &mut camera.position,
                id.strip_prefix("scene.camera.position.")
                    .unwrap_or_default(),
                value,
            )?;
            return Ok(true);
        }
        if id.starts_with("scene.camera.rotation_euler.") {
            set_euler_axis(
                &mut camera.rotation,
                id.strip_prefix("scene.camera.rotation_euler.")
                    .unwrap_or_default(),
                value,
            )?;
            return Ok(true);
        }
        if id.starts_with("scene.camera.rotation.") {
            set_axis4(
                &mut camera.rotation,
                id.strip_prefix("scene.camera.rotation.")
                    .unwrap_or_default(),
                value,
            )?;
            return Ok(true);
        }
        match id {
            "scene.camera.fovy" => {
                camera.fovy_degrees = value.number().ok_or("expected a number")? as f32
            }
            "scene.camera.near" => camera.near = value.number().ok_or("expected a number")? as f32,
            "scene.camera.far" => camera.far = value.number().ok_or("expected a number")? as f32,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_environment_property(
        &mut self,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        if !self.is_environment_selected() {
            return Ok(false);
        }
        let Some(environment) = &mut self.scene.environment else {
            return Ok(false);
        };
        match id {
            "scene.environment.sky" => {
                let sky = value.text().unwrap_or_default().trim().to_string();
                environment.sky = (!sky.is_empty()).then_some(sky);
            }
            "scene.environment.ambient" => {
                let color = value.color().ok_or("expected a colour")?;
                environment.ambient = [color[0], color[1], color[2]];
            }
            "scene.environment.intensity" => {
                environment.intensity = value.number().ok_or("expected a number")? as f32;
            }
            "scene.environment.exposure" => {
                environment.exposure = value.number().ok_or("expected a number")? as f32;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn text(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: impl Into<String>,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Text(value.into()),
        PropertyKind::Text,
    )
}

fn number(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: f64,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Number(value),
        PropertyKind::number(),
    )
}

#[allow(clippy::too_many_arguments)]
fn bounded_number(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Number(value),
        PropertyKind::bounded_number(min, max, step),
    )
}

fn push_transform_properties(transform: &TransformDef, out: &mut Vec<PropertyDescriptor>) {
    for (axis, value) in ["x", "y", "z"].iter().zip(transform.position) {
        out.push(number(
            format!("scene.position.{axis}"),
            axis.to_uppercase(),
            "Transform",
            value as f64,
        ));
    }
    for (axis, value) in ["x", "y", "z"]
        .iter()
        .zip(quaternion_to_euler_degrees(transform.rotation))
    {
        out.push(number(
            format!("scene.rotation_euler.{axis}"),
            format!("R{axis}"),
            "Transform",
            value as f64,
        ));
    }
    for (axis, value) in ["x", "y", "z"].iter().zip(transform.scale) {
        out.push(number(
            format!("scene.scale.{axis}"),
            format!("S{axis}"),
            "Transform",
            value as f64,
        ));
    }
}

fn is_shared_transform_property(id: &str) -> bool {
    id.starts_with("scene.position.")
        || id.starts_with("scene.rotation_euler.")
        || id.starts_with("scene.rotation.")
        || id.starts_with("scene.scale.")
}

fn set_transform_property(
    transform: &mut TransformDef,
    id: &str,
    value: &PropertyValue,
) -> Result<bool, String> {
    if let Some(axis) = id.strip_prefix("scene.position.") {
        set_axis3(&mut transform.position, axis, value)?;
        return Ok(true);
    }
    if let Some(axis) = id.strip_prefix("scene.rotation_euler.") {
        set_euler_axis(&mut transform.rotation, axis, value)?;
        return Ok(true);
    }
    if let Some(axis) = id.strip_prefix("scene.rotation.") {
        set_axis4(&mut transform.rotation, axis, value)?;
        return Ok(true);
    }
    if let Some(axis) = id.strip_prefix("scene.scale.") {
        set_axis3(&mut transform.scale, axis, value)?;
        return Ok(true);
    }
    Ok(false)
}

fn set_axis4(target: &mut [f32; 4], axis: &str, value: &PropertyValue) -> Result<(), String> {
    let number = value.number().ok_or("expected a number")? as f32;
    let index = match axis {
        "w" => 0,
        "x" => 1,
        "y" => 2,
        "z" => 3,
        _ => return Err(format!("unknown axis '{axis}'")),
    };
    target[index] = number;
    Ok(())
}

fn quaternion_to_euler_degrees(rotation: [f32; 4]) -> [f32; 3] {
    let [w, x, y, z] = rotation;
    let sinr_cosp = 2.0 * (w * x + y * z);
    let cosr_cosp = 1.0 - 2.0 * (x * x + y * y);
    let roll = sinr_cosp.atan2(cosr_cosp);
    let sinp = 2.0 * (w * y - z * x);
    let pitch = if sinp.abs() >= 1.0 {
        sinp.signum() * std::f32::consts::FRAC_PI_2
    } else {
        sinp.asin()
    };
    let siny_cosp = 2.0 * (w * z + x * y);
    let cosy_cosp = 1.0 - 2.0 * (y * y + z * z);
    let yaw = siny_cosp.atan2(cosy_cosp);
    [roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()]
}

fn euler_degrees_to_quaternion(euler: [f32; 3]) -> [f32; 4] {
    let [x, y, z] = euler.map(f32::to_radians);
    let (sx, cx) = (x * 0.5).sin_cos();
    let (sy, cy) = (y * 0.5).sin_cos();
    let (sz, cz) = (z * 0.5).sin_cos();
    [
        cx * cy * cz + sx * sy * sz,
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
    ]
}

fn set_euler_axis(
    rotation: &mut [f32; 4],
    axis: &str,
    value: &PropertyValue,
) -> Result<(), String> {
    let number = value.number().ok_or("expected a number")? as f32;
    let mut euler = quaternion_to_euler_degrees(*rotation);
    match axis {
        "x" => euler[0] = number,
        "y" => euler[1] = number,
        "z" => euler[2] = number,
        _ => return Err(format!("unknown euler axis '{axis}'")),
    }
    *rotation = euler_degrees_to_quaternion(euler);
    Ok(())
}

fn set_axis3(target: &mut [f32; 3], axis: &str, value: &PropertyValue) -> Result<(), String> {
    let number = value.number().ok_or("expected a number")? as f32;
    let index = match axis {
        "x" => 0,
        "y" => 1,
        "z" => 2,
        _ => return Err(format!("unknown axis '{axis}'")),
    };
    target[index] = number;
    Ok(())
}

fn shape_kind(shape: &SceneShape) -> &'static str {
    match shape {
        SceneShape::Plane { .. } => "Plane",
        SceneShape::Box { .. } => "Cube",
        SceneShape::UvSphere { .. } => "UvSphere",
        SceneShape::Icosphere { .. } => "Icosphere",
        SceneShape::Cylinder { .. } => "Cylinder",
        SceneShape::Cone { .. } => "Cone",
        SceneShape::Torus { .. } => "Torus",
        SceneShape::Capsule { .. } => "Capsule",
        SceneShape::Disk { .. } => "Disk",
        SceneShape::Terrain { .. } => "Terrain",
        SceneShape::Grid { .. } => "Grid",
    }
}

fn shape_kinds() -> Vec<&'static str> {
    vec![
        "Plane",
        "Cube",
        "UvSphere",
        "Icosphere",
        "Cylinder",
        "Cone",
        "Torus",
        "Capsule",
        "Disk",
        "Terrain",
        "Grid",
    ]
}

fn default_shape(kind: &str) -> Result<SceneShape, String> {
    Ok(match kind {
        "Plane" => SceneShape::Plane {
            size: [4.0, 4.0],
            subdivisions: 2,
        },
        "Cube" => SceneShape::Box {
            size: [1.0, 1.0, 1.0],
        },
        "UvSphere" => SceneShape::UvSphere {
            radius: 0.5,
            segments: 16,
            rings: 8,
        },
        "Icosphere" => SceneShape::Icosphere {
            radius: 0.5,
            subdivisions: 2,
        },
        "Cylinder" => SceneShape::Cylinder {
            radius: 0.5,
            height: 1.0,
            segments: 16,
        },
        "Cone" => SceneShape::Cone {
            radius: 0.5,
            height: 1.0,
            segments: 16,
        },
        "Torus" => SceneShape::Torus {
            major_radius: 0.5,
            minor_radius: 0.2,
            major_segments: 16,
            minor_segments: 8,
        },
        "Capsule" => SceneShape::Capsule {
            radius: 0.3,
            height: 1.0,
            segments: 12,
            rings: 6,
        },
        "Disk" => SceneShape::Disk {
            radius: 0.5,
            segments: 16,
        },
        "Terrain" => SceneShape::Terrain {
            width: 20.0,
            depth: 20.0,
            height: 3.0,
            subdivisions: 32,
            seed: 1,
        },
        "Grid" => SceneShape::Grid {
            width: 2.0,
            depth: 2.0,
            cols: 2,
            rows: 2,
        },
        other => return Err(format!("unknown shape '{other}'")),
    })
}

fn shape_properties(shape: &SceneShape) -> Vec<PropertyDescriptor> {
    let mut properties = Vec::new();
    match shape {
        SceneShape::Plane { size, subdivisions } => {
            properties.push(number(
                "scene.shape.size_x",
                "Size X",
                "Shape",
                size[0] as f64,
            ));
            properties.push(number(
                "scene.shape.size_y",
                "Size Y",
                "Shape",
                size[1] as f64,
            ));
            properties.push(number(
                "scene.shape.subdivisions",
                "Subdivisions",
                "Shape",
                *subdivisions as f64,
            ));
        }
        SceneShape::Box { size } => {
            for (axis, value) in ["x", "y", "z"].iter().zip(size) {
                properties.push(number(
                    format!("scene.shape.size_{axis}"),
                    format!("Size {axis}"),
                    "Shape",
                    *value as f64,
                ));
            }
        }
        SceneShape::UvSphere {
            radius,
            segments,
            rings,
        } => {
            properties.push(number(
                "scene.shape.radius",
                "Radius",
                "Shape",
                *radius as f64,
            ));
            properties.push(number(
                "scene.shape.segments",
                "Segments",
                "Shape",
                *segments as f64,
            ));
            properties.push(number("scene.shape.rings", "Rings", "Shape", *rings as f64));
        }
        SceneShape::Icosphere {
            radius,
            subdivisions,
        } => {
            properties.push(number(
                "scene.shape.radius",
                "Radius",
                "Shape",
                *radius as f64,
            ));
            properties.push(number(
                "scene.shape.subdivisions",
                "Subdivisions",
                "Shape",
                *subdivisions as f64,
            ));
        }
        SceneShape::Cylinder {
            radius,
            height,
            segments,
        }
        | SceneShape::Cone {
            radius,
            height,
            segments,
        } => {
            properties.push(number(
                "scene.shape.radius",
                "Radius",
                "Shape",
                *radius as f64,
            ));
            properties.push(number(
                "scene.shape.height",
                "Height",
                "Shape",
                *height as f64,
            ));
            properties.push(number(
                "scene.shape.segments",
                "Segments",
                "Shape",
                *segments as f64,
            ));
        }
        SceneShape::Torus {
            major_radius,
            minor_radius,
            major_segments,
            minor_segments,
        } => {
            properties.push(number(
                "scene.shape.major_radius",
                "Major radius",
                "Shape",
                *major_radius as f64,
            ));
            properties.push(number(
                "scene.shape.minor_radius",
                "Minor radius",
                "Shape",
                *minor_radius as f64,
            ));
            properties.push(number(
                "scene.shape.major_segments",
                "Major segments",
                "Shape",
                *major_segments as f64,
            ));
            properties.push(number(
                "scene.shape.minor_segments",
                "Minor segments",
                "Shape",
                *minor_segments as f64,
            ));
        }
        SceneShape::Capsule {
            radius,
            height,
            segments,
            rings,
        } => {
            properties.push(number(
                "scene.shape.radius",
                "Radius",
                "Shape",
                *radius as f64,
            ));
            properties.push(number(
                "scene.shape.height",
                "Height",
                "Shape",
                *height as f64,
            ));
            properties.push(number(
                "scene.shape.segments",
                "Segments",
                "Shape",
                *segments as f64,
            ));
            properties.push(number("scene.shape.rings", "Rings", "Shape", *rings as f64));
        }
        SceneShape::Disk { radius, segments } => {
            properties.push(number(
                "scene.shape.radius",
                "Radius",
                "Shape",
                *radius as f64,
            ));
            properties.push(number(
                "scene.shape.segments",
                "Segments",
                "Shape",
                *segments as f64,
            ));
        }
        SceneShape::Terrain {
            width,
            depth,
            height,
            subdivisions,
            seed,
        } => {
            properties.push(number("scene.shape.width", "Width", "Shape", *width as f64));
            properties.push(number("scene.shape.depth", "Depth", "Shape", *depth as f64));
            properties.push(number(
                "scene.shape.height",
                "Height",
                "Shape",
                *height as f64,
            ));
            properties.push(number(
                "scene.shape.subdivisions",
                "Subdivisions",
                "Shape",
                *subdivisions as f64,
            ));
            properties.push(number("scene.shape.seed", "Seed", "Shape", *seed as f64));
        }
        SceneShape::Grid {
            width,
            depth,
            cols,
            rows,
        } => {
            properties.push(number("scene.shape.width", "Width", "Shape", *width as f64));
            properties.push(number("scene.shape.depth", "Depth", "Shape", *depth as f64));
            properties.push(number("scene.shape.cols", "Columns", "Shape", *cols as f64));
            properties.push(number("scene.shape.rows", "Rows", "Shape", *rows as f64));
        }
    }
    properties
}

fn set_shape_property(
    shape: &mut SceneShape,
    id: &str,
    value: &PropertyValue,
) -> Result<(), String> {
    let number = || {
        value
            .number()
            .ok_or_else(|| "expected a number".to_string())
    };
    let integer = || {
        value
            .integer()
            .map(|value| value.max(1) as u32)
            .ok_or_else(|| "expected an integer".to_string())
    };
    match shape {
        SceneShape::Plane { size, subdivisions } => match id {
            "scene.shape.size_x" => size[0] = number()? as f32,
            "scene.shape.size_y" => size[1] = number()? as f32,
            "scene.shape.subdivisions" => *subdivisions = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Box { size } => match id {
            "scene.shape.size_x" => size[0] = number()? as f32,
            "scene.shape.size_y" => size[1] = number()? as f32,
            "scene.shape.size_z" => size[2] = number()? as f32,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::UvSphere {
            radius,
            segments,
            rings,
        } => match id {
            "scene.shape.radius" => *radius = number()? as f32,
            "scene.shape.segments" => *segments = integer()?,
            "scene.shape.rings" => *rings = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Icosphere {
            radius,
            subdivisions,
        } => match id {
            "scene.shape.radius" => *radius = number()? as f32,
            "scene.shape.subdivisions" => *subdivisions = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Cylinder {
            radius,
            height,
            segments,
        }
        | SceneShape::Cone {
            radius,
            height,
            segments,
        } => match id {
            "scene.shape.radius" => *radius = number()? as f32,
            "scene.shape.height" => *height = number()? as f32,
            "scene.shape.segments" => *segments = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Torus {
            major_radius,
            minor_radius,
            major_segments,
            minor_segments,
        } => match id {
            "scene.shape.major_radius" => *major_radius = number()? as f32,
            "scene.shape.minor_radius" => *minor_radius = number()? as f32,
            "scene.shape.major_segments" => *major_segments = integer()?,
            "scene.shape.minor_segments" => *minor_segments = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Capsule {
            radius,
            height,
            segments,
            rings,
        } => match id {
            "scene.shape.radius" => *radius = number()? as f32,
            "scene.shape.height" => *height = number()? as f32,
            "scene.shape.segments" => *segments = integer()?,
            "scene.shape.rings" => *rings = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Disk { radius, segments } => match id {
            "scene.shape.radius" => *radius = number()? as f32,
            "scene.shape.segments" => *segments = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Terrain {
            width,
            depth,
            height,
            subdivisions,
            seed,
        } => match id {
            "scene.shape.width" => *width = number()? as f32,
            "scene.shape.depth" => *depth = number()? as f32,
            "scene.shape.height" => *height = number()? as f32,
            "scene.shape.subdivisions" => *subdivisions = integer()?,
            "scene.shape.seed" => *seed = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
        SceneShape::Grid {
            width,
            depth,
            cols,
            rows,
        } => match id {
            "scene.shape.width" => *width = number()? as f32,
            "scene.shape.depth" => *depth = number()? as f32,
            "scene.shape.cols" => *cols = integer()?,
            "scene.shape.rows" => *rows = integer()?,
            _ => return Err(format!("unknown shape property '{id}'")),
        },
    }
    Ok(())
}

fn light_kind_name(kind: SceneLightKind) -> &'static str {
    match kind {
        SceneLightKind::Point => "Point",
        SceneLightKind::Directional => "Directional",
        SceneLightKind::Spot => "Spot",
    }
}

fn toggle(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: bool,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Bool(value),
        PropertyKind::Bool,
    )
}

fn bus_choice(bus: &SceneAudioBus) -> PropertyKind {
    let mut options: Vec<String> = ["master", "music", "sfx", "ui", "ambient", "voice"]
        .into_iter()
        .map(str::to_string)
        .collect();
    if let SceneAudioBus::Custom(name) = bus
        && !options.iter().any(|option| option == name)
    {
        options.push(name.clone());
    }
    PropertyKind::choice(options)
}

fn attenuation_name(attenuation: SceneAudioAttenuation) -> &'static str {
    match attenuation {
        SceneAudioAttenuation::Linear => "Linear",
        SceneAudioAttenuation::EaseIn => "EaseIn",
        SceneAudioAttenuation::EaseOut => "EaseOut",
        SceneAudioAttenuation::None => "None",
    }
}

fn hrtf_quality_name(quality: SceneAudioHrtfQuality) -> &'static str {
    match quality {
        SceneAudioHrtfQuality::Low => "Low",
        SceneAudioHrtfQuality::Medium => "Medium",
        SceneAudioHrtfQuality::High => "High",
    }
}

fn zone_shape_kind(shape: &SceneAudioZoneShape) -> &'static str {
    match shape {
        SceneAudioZoneShape::Sphere { .. } => "Sphere",
        SceneAudioZoneShape::Box { .. } => "Box",
    }
}

fn acoustics_name(acoustics: SceneAudioAcoustics) -> &'static str {
    match acoustics {
        SceneAudioAcoustics::Outdoor => "Outdoor",
        SceneAudioAcoustics::SmallRoom => "SmallRoom",
        SceneAudioAcoustics::Hall => "Hall",
        SceneAudioAcoustics::Cave => "Cave",
        SceneAudioAcoustics::Muffled => "Muffled",
    }
}

fn trigger_mode_name(mode: SceneAudioTriggerMode) -> &'static str {
    match mode {
        SceneAudioTriggerMode::Once => "Once",
        SceneAudioTriggerMode::EveryEnter => "EveryEnter",
        SceneAudioTriggerMode::LoopWhileInside => "LoopWhileInside",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_procgeo::scene::{SceneCamera, SceneEnvironment, SceneLight};

    fn scene() -> SceneEditorDocument {
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "red",
            SceneMaterial::Color {
                albedo: [1.0, 0.0, 0.0, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: Some("cube".into()),
            label: Some("Cube".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "red".into(),
            transform: TransformDef::default(),
            material_override: None,
        });
        scene.lights.push(SceneLight {
            id: Some("key".into()),
            label: Some("Key".into()),
            ..Default::default()
        });
        scene.camera = Some(SceneCamera::default());
        scene.environment = Some(SceneEnvironment::default());
        SceneEditorDocument::new(scene)
    }

    #[test]
    fn outliner_lists_entities_lights_camera_and_environment() {
        let document = scene();
        let ids: Vec<String> = document
            .outliner()
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(
            ids,
            vec!["cube", "key", "__scene_camera", "__scene_environment"]
        );
    }

    #[test]
    fn transform_and_material_edits_mark_the_document_dirty() {
        let mut document = scene();
        document.set_selection(Selection::single("cube"));
        document
            .set_property("scene.position.y", PropertyValue::Number(2.0))
            .unwrap();
        document
            .set_property("scene.material.roughness", PropertyValue::Number(0.25))
            .unwrap();
        assert_eq!(document.entity(0).unwrap().transform.position[1], 2.0);
        assert!(document.is_dirty());
    }

    #[test]
    fn light_and_environment_properties_round_trip() {
        let mut document = scene();
        document.set_selection(Selection::single("key"));
        document
            .set_property("scene.light.intensity", PropertyValue::Number(3.5))
            .unwrap();
        document
            .set_property(
                "scene.light.kind",
                PropertyValue::Choice("Directional".into()),
            )
            .unwrap();
        document.set_selection(Selection::single("__scene_environment"));
        document
            .set_property("scene.environment.intensity", PropertyValue::Number(0.8))
            .unwrap();
        let source = document.to_ron().unwrap();
        let parsed = SceneEditorDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.scene.lights[0].intensity, 3.5);
        assert_eq!(parsed.scene.environment.unwrap().intensity, 0.8);
    }

    #[test]
    fn procedural_entity_material_overrides_are_editable_and_saved() {
        let mut document = scene();
        document.set_selection(Selection::single("cube"));
        let override_ = ignit_shader_pbr::PbrMaterialOverride {
            metallic: Some(ignit_shader_pbr::PbrScalarChannelOverride {
                mode: ignit_shader_pbr::PbrChannelMode::Value,
                value: 0.75,
                texture: None,
            }),
            ..Default::default()
        };
        document
            .set_selected_entity_material_override(Some(override_.clone()))
            .unwrap();
        assert_eq!(
            document.selected_entity_entry().unwrap().material_override,
            Some(override_.clone())
        );
        let source = document.to_ron().unwrap();
        let parsed = SceneEditorDocument::from_ron(&source).unwrap();
        assert_eq!(
            parsed.scene().entities[0].material_override,
            Some(override_)
        );
        document
            .set_selected_entity_material_override(None)
            .unwrap();
        assert!(
            document
                .selected_entity_entry()
                .unwrap()
                .material_override
                .is_none()
        );
    }

    #[test]
    fn import_adjustments_are_edited_and_saved_separately_from_placement() {
        let mut document = scene();
        let placement = TransformDef {
            position: [5.0, 0.0, 0.0],
            rotation: [1.0, 0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        };
        let adjustments = TransformDef {
            position: [1.0, 2.0, 3.0],
            rotation: [1.0, 0.0, 0.0, 0.0],
            scale: [2.0, 2.0, 2.0],
        };
        let id = document
            .add_model_imported("Models/Test.glb", placement.clone(), adjustments.clone())
            .unwrap();
        assert_eq!(document.selection().primary(), Some(id.as_str()));
        let model = document.selected_model_entry().unwrap();
        assert_eq!(model.transform, placement);
        assert_eq!(model.import_adjustments, adjustments);
        let effective = model.effective_transform();
        assert!((effective.position[0] - 6.0).abs() < 1.0e-5);
        assert!((effective.position[1] - 2.0).abs() < 1.0e-5);
        assert!((effective.position[2] - 3.0).abs() < 1.0e-5);
        assert!((effective.scale[0] - 2.0).abs() < 1.0e-5);

        document
            .set_selected_model_import_adjustments(TransformDef::default())
            .unwrap();
        assert_eq!(
            document.selected_model_entry().unwrap().transform,
            placement
        );
        assert!(
            document
                .selected_model_entry()
                .unwrap()
                .import_adjustments
                .is_identity()
        );

        document
            .set_selected_model_import_adjustments(adjustments.clone())
            .unwrap();
        let source = document.to_ron().unwrap();
        let parsed = SceneEditorDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.scene().models[0].transform, placement);
        assert_eq!(parsed.scene().models[0].import_adjustments, adjustments);
    }

    #[test]
    fn models_appear_in_the_outliner_and_edit_like_scene_nodes() {
        let mut scene = scene().scene().clone();
        scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some("fox".into()),
            label: Some("Fox".into()),
            path: "Models/Fox.glb".into(),
            transform: TransformDef::default(),
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        let mut document = SceneEditorDocument::new(scene);
        assert!(document.outliner().iter().any(|item| item.id == "fox"));
        document.set_selection(Selection::single("fox"));
        assert!(
            document
                .properties()
                .iter()
                .any(|p| p.id == "scene.model.path")
        );
        document
            .set_property("scene.position.x", PropertyValue::Number(7.0))
            .unwrap();
        assert_eq!(document.scene().models[0].transform.position[0], 7.0);
        assert!(document.selected_model().is_some());

        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(document.scene().models.len(), 2);
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene().models.len(), 1);
    }

    #[test]
    fn model_import_fit_and_material_overrides_round_trip() {
        let mut document = scene();
        let id = document.add_model_from_path("Models/Helmet.glb").unwrap();
        assert_eq!(document.selection().primary(), Some(id.as_str()));
        document
            .set_selected_model_transform(TransformDef {
                position: [1.0, 2.0, 3.0],
                rotation: [1.0, 0.0, 0.0, 0.0],
                scale: [0.5, 0.5, 0.5],
            })
            .unwrap();
        document
            .set_selected_model_material_override(
                0,
                0,
                Some(ignit_shader_pbr::PbrMaterialOverride {
                    base_color: Some(ignit_shader_pbr::PbrColorChannelOverride {
                        mode: ignit_shader_pbr::PbrChannelMode::Value,
                        value: [0.2, 0.4, 0.6, 1.0],
                        texture: None,
                    }),
                    metallic: Some(ignit_shader_pbr::PbrScalarChannelOverride {
                        mode: ignit_shader_pbr::PbrChannelMode::Value,
                        value: 0.5,
                        texture: None,
                    }),
                    roughness: Some(ignit_shader_pbr::PbrScalarChannelOverride {
                        mode: ignit_shader_pbr::PbrChannelMode::Value,
                        value: 0.25,
                        texture: None,
                    }),
                    ..Default::default()
                }),
            )
            .unwrap();
        assert!(
            document
                .selected_model_entry()
                .unwrap()
                .material_overrides
                .iter()
                .any(|entry| entry.part == 0 && entry.slot == 0)
        );

        let source = document.to_ron().unwrap();
        let mut loaded = SceneEditorDocument::from_ron(&source).unwrap();
        loaded.set_selection(Selection::single(id.clone()));
        let model = loaded.selected_model_entry().unwrap();
        assert_eq!(model.path, "Models/Helmet.glb");
        assert_eq!(model.transform.position, [1.0, 2.0, 3.0]);
        assert_eq!(model.material_overrides.len(), 1);

        loaded
            .set_selected_model_material_override(0, 0, None)
            .unwrap();
        assert!(
            loaded
                .selected_model_entry()
                .unwrap()
                .material_overrides
                .is_empty()
        );
    }

    #[test]
    fn material_scalar_properties_are_bounded_to_unit_range() {
        let mut document = scene();
        document.set_selection(Selection::single("cube"));
        let properties = document.properties();
        for id in ["scene.material.metallic", "scene.material.roughness"] {
            let property = properties
                .iter()
                .find(|property| property.id == id)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(matches!(
                property.kind,
                PropertyKind::Number {
                    min: Some(min),
                    max: Some(max),
                    ..
                } if (min - 0.0).abs() < 1.0e-6 && (max - 1.0).abs() < 1.0e-6
            ));
        }
        document
            .set_property("scene.material.metallic", PropertyValue::Number(4.0))
            .unwrap();
        document
            .set_property("scene.material.roughness", PropertyValue::Number(-2.0))
            .unwrap();
        let SceneMaterial::Color {
            metallic,
            roughness,
            ..
        } = document.scene().materials.get("red").unwrap()
        else {
            panic!("expected colour material");
        };
        assert!((*metallic - 1.0).abs() < 1.0e-6);
        assert!((*roughness - 0.0).abs() < 1.0e-6);
    }

    #[test]
    fn euler_rotation_properties_convert_to_quaternion() {
        let mut document = scene();
        document.set_selection(Selection::single("cube"));
        let properties = document.properties();
        assert!(
            properties
                .iter()
                .any(|property| property.id == "scene.rotation_euler.y"),
            "Euler rotation property is exposed"
        );
        assert!(
            !properties
                .iter()
                .any(|property| property.id == "scene.rotation.x"),
            "raw quaternion component rows are hidden"
        );
        document
            .set_property("scene.rotation_euler.y", PropertyValue::Number(90.0))
            .unwrap();
        let rotation = document.scene.entities[0].transform.rotation;
        assert!((rotation[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        assert!((rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        let euler = quaternion_to_euler_degrees(rotation);
        assert!(
            euler[1].abs() > 89.9 && euler[1].abs() < 90.1,
            "Y rotation round-trips as 90 degrees, got {euler:?}"
        );
    }

    #[test]
    fn structural_commands_add_and_remove_entities() {
        let mut document = scene();
        document.command(EditorCommand::AddItem).unwrap();
        assert_eq!(document.scene.entities.len(), 2);
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene.entities.len(), 1);
    }

    fn multi_selection_scene() -> SceneEditorDocument {
        let mut scene = scene().scene().clone();
        scene.entities.push(EntityDescriptor {
            physics: None,
            id: Some("sphere".into()),
            label: Some("Sphere".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "red".into(),
            transform: TransformDef {
                position: [1.0, 2.0, 3.0],
                ..Default::default()
            },
            material_override: None,
        });
        scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some("fox".into()),
            label: Some("Fox".into()),
            path: "Models/Fox.glb".into(),
            transform: TransformDef {
                position: [4.0, 5.0, 6.0],
                ..Default::default()
            },
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        SceneEditorDocument::new(scene)
    }

    #[test]
    fn multi_selection_transform_properties_apply_to_all_compatible_objects() {
        let mut document = multi_selection_scene();
        document.set_selection(Selection::multiple(["cube", "fox", "sphere"]));
        assert_eq!(document.selection().primary(), Some("sphere"));
        assert_eq!(document.selected_entity(), Some(1));
        assert_eq!(document.selected_model(), None);

        document
            .set_property("scene.position.x", PropertyValue::Number(9.0))
            .unwrap();
        document
            .set_property("scene.scale.y", PropertyValue::Number(2.0))
            .unwrap();
        document
            .set_property("scene.rotation_euler.y", PropertyValue::Number(90.0))
            .unwrap();
        assert_eq!(document.scene.entities[0].transform.position[0], 9.0);
        assert_eq!(document.scene.entities[1].transform.position[0], 9.0);
        assert_eq!(document.scene.models[0].transform.position[0], 9.0);
        assert_eq!(document.scene.entities[0].transform.scale[1], 2.0);
        assert_eq!(document.scene.entities[1].transform.scale[1], 2.0);
        assert_eq!(document.scene.models[0].transform.scale[1], 2.0);
        for rotation in [
            document.scene.entities[0].transform.rotation,
            document.scene.entities[1].transform.rotation,
            document.scene.models[0].transform.rotation,
        ] {
            assert!((rotation[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
            assert!((rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        }

        // Non-transform properties still edit only the primary item.
        document
            .set_property("scene.label", PropertyValue::Text("Renamed".into()))
            .unwrap();
        assert_eq!(document.scene.entities[1].label.as_deref(), Some("Renamed"));
        assert_eq!(document.scene.entities[0].label.as_deref(), Some("Cube"));
        assert_eq!(document.scene.models[0].label.as_deref(), Some("Fox"));
    }

    #[test]
    fn multi_selection_model_primary_resolves_entity_and_model_ids() {
        let mut document = multi_selection_scene();
        document.set_selection(Selection::multiple(["cube", "fox"]));
        assert_eq!(document.selection().primary(), Some("fox"));
        assert_eq!(document.selected_entity(), None);
        assert_eq!(document.selected_model(), Some(0));
        assert!(
            document
                .properties()
                .iter()
                .any(|property| property.id == "scene.model.path")
        );
        document
            .set_property(
                "scene.model.path",
                PropertyValue::Text("Models/Other.glb".into()),
            )
            .unwrap();
        assert_eq!(document.scene.models[0].path, "Models/Other.glb");
    }

    #[test]
    fn multi_selection_duplicate_and_delete_operate_on_the_whole_selection() {
        let mut document = multi_selection_scene();
        document.set_selection(Selection::multiple(["cube", "fox", "key"]));
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(document.scene.entities.len(), 3);
        assert_eq!(document.scene.models.len(), 2);
        assert_eq!(document.scene.lights.len(), 2);
        assert_eq!(document.selection().len(), 3);
        let duplicates = document.selection().ids().to_vec();
        assert!(duplicates.iter().all(|id| id != "cube"));
        assert!(duplicates.iter().all(|id| id != "fox"));
        assert!(duplicates.iter().all(|id| id != "key"));

        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene.entities.len(), 2);
        assert_eq!(document.scene.models.len(), 1);
        assert_eq!(document.scene.lights.len(), 1);
        assert!(document.selection().is_empty());

        // Single-item duplicate/delete keeps the single primary selection.
        document.set_selection(Selection::single("cube"));
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(document.scene.entities.len(), 3);
        assert_eq!(document.selection().len(), 1);
        let duplicate = document.selection().primary().unwrap().to_string();
        assert_ne!(duplicate, "cube");
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene.entities.len(), 2);
        assert!(
            document
                .scene
                .entities
                .iter()
                .any(|e| e.id.as_deref() == Some("cube"))
        );

        document.set_selection(Selection::multiple([
            "__scene_camera",
            "__scene_environment",
        ]));
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert!(document.scene.camera.is_none());
        assert!(document.scene.environment.is_none());
        assert!(document.selection().is_empty());
    }

    #[test]
    fn example_scene_asset_parses() {
        let source = include_str!("../../../Examples/editor/Assets/Scenes/scene_demo.ron");
        let document = SceneEditorDocument::from_ron(source).unwrap();
        assert!(!document.scene().entities.is_empty());
        assert!(!document.scene().lights.is_empty());
        assert!(document.scene().camera.is_some());
        assert!(document.scene().environment.is_some());
    }

    #[test]
    fn audio_entries_appear_in_outliner_and_edit_properties() {
        let mut scene = scene().scene().clone();
        scene.add_audio_source(SceneAudioSource {
            id: Some("ambience".into()),
            label: Some("Room ambience".into()),
            clip: "Audio/room_ambience.wav".into(),
            ..Default::default()
        });
        scene.add_audio_zone(SceneAudioZone {
            id: Some("room".into()),
            label: Some("Audio room".into()),
            trigger: Some(SceneAudioTrigger {
                clip: "Audio/room_enter.wav".into(),
                mode: SceneAudioTriggerMode::EveryEnter,
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut document = SceneEditorDocument::new(scene);
        let ids: Vec<String> = document
            .outliner()
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(
            ids,
            vec![
                "cube",
                "key",
                "ambience",
                "room",
                "__scene_camera",
                "__scene_environment"
            ]
        );

        document.set_selection(Selection::single("ambience"));
        let properties = document.properties();
        for id in [
            "scene.audio_source.clip",
            "scene.audio_source.bus",
            "scene.audio_source.volume",
            "scene.audio_source.looping",
            "scene.audio_source.position.x",
            "scene.audio_source.hrtf.enabled",
            "scene.audio_source.autoplay",
        ] {
            assert!(
                properties.iter().any(|property| property.id == id),
                "missing {id}"
            );
        }
        document
            .set_property(
                "scene.audio_source.bus",
                PropertyValue::Choice("ambient".into()),
            )
            .unwrap();
        document
            .set_property("scene.audio_source.volume", PropertyValue::Number(0.4))
            .unwrap();
        document
            .set_property("scene.audio_source.looping", PropertyValue::Bool(true))
            .unwrap();
        document
            .set_property("scene.audio_source.hrtf.enabled", PropertyValue::Bool(true))
            .unwrap();
        document
            .set_property(
                "scene.audio_source.hrtf.quality",
                PropertyValue::Choice("High".into()),
            )
            .unwrap();
        document
            .set_property("scene.audio_source.position.x", PropertyValue::Number(3.0))
            .unwrap();
        let source = document.selected_audio_source_entry().unwrap().clone();
        assert_eq!(source.bus, SceneAudioBus::Ambient);
        assert!((source.volume - 0.4).abs() < 1.0e-6);
        assert!(source.looping);
        assert!(source.hrtf.enabled);
        assert_eq!(source.hrtf.quality, SceneAudioHrtfQuality::High);
        assert_eq!(source.position[0], 3.0);

        document.set_selection(Selection::single("room"));
        let properties = document.properties();
        for id in [
            "scene.audio_zone.shape.kind",
            "scene.audio_zone.shape.half_extents.x",
            "scene.audio_zone.acoustics",
            "scene.audio_zone.isolation",
            "scene.audio_zone.trigger.enabled",
            "scene.audio_zone.trigger.clip",
            "scene.audio_zone.trigger.mode",
            "scene.audio_zone.rotation_euler.y",
        ] {
            assert!(
                properties.iter().any(|property| property.id == id),
                "missing {id}"
            );
        }
        document
            .set_property(
                "scene.audio_zone.shape.kind",
                PropertyValue::Choice("Sphere".into()),
            )
            .unwrap();
        document
            .set_property("scene.audio_zone.shape.radius", PropertyValue::Number(7.5))
            .unwrap();
        document
            .set_property("scene.audio_zone.priority", PropertyValue::Integer(-2))
            .unwrap();
        document
            .set_property(
                "scene.audio_zone.acoustics",
                PropertyValue::Choice("Cave".into()),
            )
            .unwrap();
        document
            .set_property("scene.audio_zone.isolation", PropertyValue::Number(0.6))
            .unwrap();
        document
            .set_property(
                "scene.audio_zone.rotation_euler.y",
                PropertyValue::Number(90.0),
            )
            .unwrap();
        document
            .set_property(
                "scene.audio_zone.trigger.mode",
                PropertyValue::Choice("LoopWhileInside".into()),
            )
            .unwrap();
        document
            .set_property(
                "scene.audio_zone.trigger.bus",
                PropertyValue::Choice("ui".into()),
            )
            .unwrap();
        document
            .set_property(
                "scene.audio_zone.trigger.volume",
                PropertyValue::Number(0.25),
            )
            .unwrap();
        let zone = document.selected_audio_zone_entry().unwrap().clone();
        assert_eq!(zone.shape, SceneAudioZoneShape::Sphere { radius: 7.5 });
        assert_eq!(zone.priority, -2);
        assert_eq!(zone.acoustics, SceneAudioAcoustics::Cave);
        assert!((zone.isolation - 0.6).abs() < 1.0e-6);
        assert!((zone.rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        let trigger = zone.trigger.unwrap();
        assert_eq!(trigger.mode, SceneAudioTriggerMode::LoopWhileInside);
        assert_eq!(trigger.bus, SceneAudioBus::Ui);
        assert!((trigger.volume - 0.25).abs() < 1.0e-6);

        document
            .set_property(
                "scene.audio_zone.trigger.enabled",
                PropertyValue::Bool(false),
            )
            .unwrap();
        assert!(
            document
                .selected_audio_zone_entry()
                .unwrap()
                .trigger
                .is_none()
        );
        document
            .set_property(
                "scene.audio_zone.trigger.enabled",
                PropertyValue::Bool(true),
            )
            .unwrap();
        assert!(
            document
                .selected_audio_zone_entry()
                .unwrap()
                .trigger
                .is_some()
        );
    }

    #[test]
    fn audio_entries_duplicate_move_remove_and_round_trip() {
        let mut document = scene();
        let source_id = document.add_audio_source(SceneAudioSource {
            clip: "Audio/click.wav".into(),
            looping: true,
            ..Default::default()
        });
        assert_eq!(
            document.selected_audio_source_entry().unwrap().clip,
            "Audio/click.wav"
        );
        assert_eq!(document.selection().primary(), Some(source_id.as_str()));

        document.command(EditorCommand::DuplicateSelection).unwrap();
        let copy_id = document.selection().primary().unwrap().to_string();
        assert_ne!(copy_id, source_id);
        assert_eq!(document.scene().audio_sources.len(), 2);
        document
            .set_property("scene.id", PropertyValue::Text("click_copy".into()))
            .unwrap();
        assert_eq!(document.selection().primary(), Some("click_copy"));
        assert_eq!(
            document.scene().audio_sources[1].id.as_deref(),
            Some("click_copy")
        );
        assert!(
            document
                .set_property("scene.id", PropertyValue::Text("cube".into()))
                .is_err()
        );
        assert_eq!(
            document.scene().audio_sources[1].id.as_deref(),
            Some("click_copy")
        );
        document.command(EditorCommand::MoveUp).unwrap();
        assert_eq!(
            document.scene().audio_sources[0].id.as_deref(),
            Some("click_copy")
        );

        let zone_id = document.add_audio_zone(SceneAudioZone {
            label: Some("Hall".into()),
            acoustics: SceneAudioAcoustics::Cave,
            trigger: Some(SceneAudioTrigger {
                clip: "Audio/chime.wav".into(),
                mode: SceneAudioTriggerMode::Once,
                cooldown: 1.5,
                ..Default::default()
            }),
            ..Default::default()
        });
        let source = document.to_ron().unwrap();
        let parsed = SceneEditorDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.scene().audio_sources.len(), 2);
        assert_eq!(parsed.scene().audio_zones.len(), 1);
        let saved_zone = parsed
            .scene()
            .audio_zones
            .iter()
            .find(|zone| zone.id.as_deref() == Some(zone_id.as_str()))
            .expect("saved audio zone");
        assert_eq!(saved_zone.acoustics, SceneAudioAcoustics::Cave);
        assert_eq!(saved_zone.trigger.as_ref().unwrap().clip, "Audio/chime.wav");
        assert_eq!(saved_zone.trigger.as_ref().unwrap().cooldown, 1.5);

        let mut document = parsed;
        document.set_selection(Selection::single(zone_id));
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(document.scene().audio_zones.len(), 2);
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene().audio_zones.len(), 1);
        document.set_selection(Selection::single("click_copy"));
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.scene().audio_sources.len(), 1);
    }

    #[test]
    fn duplicate_audio_ids_are_reported_and_missing_clips_warn() {
        let mut document = SceneEditorDocument::new(SceneBuilder::new());
        document.scene_mut().audio_sources.push(SceneAudioSource {
            id: Some("same".into()),
            clip: String::new(),
            ..Default::default()
        });
        document.scene_mut().audio_sources.push(SceneAudioSource {
            id: Some("other".into()),
            clip: "Audio/a.wav".into(),
            ..Default::default()
        });
        document.set_selection(Selection::single("same"));
        document.scene_mut().audio_sources[1].id = Some("same".into());
        document
            .set_property("scene.label", PropertyValue::Text("Renamed".into()))
            .unwrap();
        assert!(
            document
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.message.contains("duplicate scene ID 'same'"))
        );
        assert!(
            document
                .diagnostics()
                .iter()
                .any(|diagnostic| { diagnostic.message.contains("has no clip") })
        );
    }

    #[test]
    fn save_to_dispatches_by_extension() {
        let source = include_str!("../../../Examples/editor/Assets/Scenes/scene_demo.ron");
        let directory = std::env::temp_dir().join(format!(
            "ignit-scene-editor-formats-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let baseline =
            serde_json::to_value(SceneEditorDocument::from_ron(source).unwrap().scene()).unwrap();
        for format in DocumentFormat::ALL {
            let path = directory.join(format!("scene.{}", format.extension()));
            let mut document = SceneEditorDocument::from_ron(source).unwrap();
            document.save_to(path.to_str().unwrap()).unwrap();
            let loaded = SceneEditorDocument::load(&path).unwrap();
            assert_eq!(
                serde_json::to_value(loaded.scene()).unwrap(),
                baseline,
                "{}",
                format.name()
            );
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn scene_layers_round_trip_and_edit_through_the_outliner() {
        let mut document = scene();
        let selection = document.add_layer("UI/Hud.ui.ron").unwrap();
        assert_eq!(selection, "__scene_layer:hud");
        assert!(document.is_dirty());
        let rows = document.outliner();
        assert_eq!(rows.last().unwrap().id, "__scene_layer:hud");
        assert!(rows.last().unwrap().label.contains("[ui]"));
        assert!(!rows[rows.len() - 2].is_last);
        let properties: Vec<String> = document
            .properties()
            .into_iter()
            .map(|property| property.id)
            .collect();
        assert_eq!(
            properties,
            vec!["layer.id", "layer.label", "layer.path", "layer.visible"]
        );
        document
            .set_property("layer.label", PropertyValue::Text("Overlay".into()))
            .unwrap();
        document
            .set_property("layer.visible", PropertyValue::Bool(false))
            .unwrap();
        assert!(!document.layers()[0].visible);
        assert_eq!(document.layers()[0].label.as_deref(), Some("Overlay"));
        assert!(
            document
                .set_property("layer.path", PropertyValue::Text("../bad.ron".into()))
                .is_err()
        );
        document
            .set_property("layer.id", PropertyValue::Text("overlay".into()))
            .unwrap();
        assert_eq!(
            document.selection().primary(),
            Some("__scene_layer:overlay")
        );
        document.command(EditorCommand::DuplicateSelection).unwrap();
        assert_eq!(
            document.selection().primary(),
            Some("__scene_layer:overlay_copy")
        );
        document.command(EditorCommand::MoveUp).unwrap();
        assert_eq!(document.layers()[0].id, "overlay_copy");
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert_eq!(document.layers().len(), 1);
        document.set_selection(Selection::single("__scene_layer:overlay"));

        let snapshot = document.snapshot();
        document.command(EditorCommand::RemoveSelection).unwrap();
        assert!(document.layers().is_empty());
        document.restore(snapshot).unwrap();
        assert_eq!(document.layers().len(), 1);

        let source = document.to_ron().unwrap();
        let parsed = SceneDocument::from_ron(&source).unwrap();
        assert_eq!(parsed.kind(), SceneKind::Scene3D);
        assert_eq!(parsed.layers.len(), 1);
        assert_eq!(parsed.layers[0].id, "overlay");
        let reloaded = SceneEditorDocument::from_ron(&source).unwrap();
        assert_eq!(reloaded.layers(), document.layers());
    }

    #[test]
    fn groups_nest_outliner_rows_and_preserve_world_transforms() {
        let mut scene = SceneBuilder::new();
        scene.add_group(SceneGroup {
            id: Some("group".into()),
            label: Some("Rig".into()),
            transform: TransformDef {
                position: [5.0, 0.0, 0.0],
                ..Default::default()
            },
        });
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: Some("child".into()),
            label: Some("Child".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef {
                position: [1.0, 0.0, 0.0],
                ..Default::default()
            },
            material_override: None,
        });
        scene.materials.insert(
            "m".into(),
            SceneMaterial::Color {
                albedo: [1.0; 4],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        let mut document = SceneEditorDocument::new(scene);
        document
            .set_parent_for_test("child", Some("group"))
            .unwrap();

        let rows = document.outliner();
        let group_row = rows.iter().find(|row| row.id == "group").unwrap();
        let child_row = rows.iter().find(|row| row.id == "child").unwrap();
        assert_eq!(group_row.depth, 0);
        assert_eq!(child_row.depth, 1);
        assert!(
            rows.iter().position(|row| row.id == "group")
                < rows.iter().position(|row| row.id == "child")
        );
        assert_eq!(
            document.transform_for_id("child").unwrap().position,
            [6.0, 0.0, 0.0]
        );

        // Dragging the child in world space stores a local transform.
        document.set_selection(Selection::single("child"));
        assert!(document.set_selected_transforms(&[(
            "child".into(),
            TransformDef {
                position: [8.0, 0.0, 0.0],
                ..Default::default()
            },
        )]));
        assert_eq!(
            document.scene().entities[0].transform.position,
            [3.0, 0.0, 0.0]
        );
        assert_eq!(
            document.transform_for_id("child").unwrap().position,
            [8.0, 0.0, 0.0]
        );

        document.set_selection(Selection::single("group"));
        let properties = document.properties();
        assert!(
            properties
                .iter()
                .any(|property| property.id == "scene.position.x")
        );
        document
            .set_property("scene.parent", PropertyValue::Text("child".into()))
            .unwrap_err();
    }

    #[test]
    fn grouping_reparenting_and_parented_adds_preserve_world_transforms() {
        let mut scene = SceneBuilder::new();
        scene.materials.insert(
            "m".into(),
            SceneMaterial::Color {
                albedo: [1.0; 4],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.groups.push(SceneGroup {
            id: Some("rig".into()),
            label: Some("Rig".into()),
            transform: TransformDef {
                position: [5.0, 0.0, 0.0],
                ..Default::default()
            },
        });
        scene.entities.push(EntityDescriptor {
            physics: None,
            id: Some("child".into()),
            label: Some("Child".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef {
                position: [1.0, 0.0, 0.0],
                ..Default::default()
            },
            material_override: None,
        });
        scene.set_parent("child", Some("rig")).unwrap();

        let mut document = SceneEditorDocument::new(scene);
        document.set_selection(Selection::single("rig"));
        assert_eq!(document.insertion_parent().as_deref(), Some("rig"));
        assert!(
            !document
                .parent_group_candidates()
                .iter()
                .any(|(id, _)| id == "rig"),
            "a selected group is not its own move target"
        );

        let added = document
            .add_procedural_entity_in_parent(
                "Added",
                SceneShape::Box {
                    size: [1.0, 1.0, 1.0],
                },
                SceneMaterial::Color {
                    albedo: [0.5; 4],
                    metallic: 0.0,
                    roughness: 0.5,
                },
                None,
                TransformDef {
                    position: [8.0, 0.0, 0.0],
                    ..Default::default()
                },
                Some("rig"),
            )
            .unwrap();
        assert_eq!(
            document.transform_for_id(&added).unwrap().position,
            [8.0, 0.0, 0.0]
        );
        assert_eq!(
            document.scene().entities[1].transform.position,
            [3.0, 0.0, 0.0]
        );
        assert_eq!(document.insertion_parent().as_deref(), Some("rig"));

        document.set_selection(Selection::multiple(["child", added.as_str()]));
        let group = document.group_selection().unwrap();
        assert_eq!(document.scene().parent_of("child"), Some(group.as_str()));
        assert_eq!(document.scene().parent_of(&added), Some(group.as_str()));
        assert_eq!(
            document.transform_for_id("child").unwrap().position,
            [6.0, 0.0, 0.0]
        );
        assert_eq!(
            document.transform_for_id(&added).unwrap().position,
            [8.0, 0.0, 0.0]
        );

        document.set_selection(Selection::single("child"));
        assert_eq!(document.reparent_selection(Some("rig")).unwrap(), 1);
        assert_eq!(document.scene().parent_of("child"), Some("rig"));
        assert_eq!(
            document.transform_for_id("child").unwrap().position,
            [6.0, 0.0, 0.0]
        );

        document.set_selection(Selection::single(group.as_str()));
        assert_eq!(document.ungroup_selection().unwrap(), 1);
        assert!(!document.scene().node_exists(&group));
        assert_eq!(
            document.transform_for_id(&added).unwrap().position,
            [8.0, 0.0, 0.0]
        );
    }

    #[test]
    fn deleting_a_group_cleans_its_parent_relationships() {
        let mut doc = SceneEditorDocument::new(SceneBuilder::new());
        let group = doc.add_group(SceneGroup {
            id: None,
            label: Some("Group".into()),
            transform: TransformDef::default(),
        });
        doc.command(EditorCommand::AddItem).unwrap();
        let entity = doc.selection().primary().unwrap().to_string();
        doc.scene.set_parent(&entity, Some(&group)).unwrap();
        doc.set_selection(Selection::single(group));
        doc.command(EditorCommand::RemoveSelection).unwrap();
        assert!(doc.scene().groups.is_empty());
        assert!(doc.scene().parents.is_empty());
        assert!(doc.scene().node_exists(&entity));
    }

    impl SceneEditorDocument {
        #[cfg(test)]
        fn set_parent_for_test(&mut self, child: &str, parent: Option<&str>) -> Result<(), String> {
            self.scene.set_parent(child, parent)
        }
    }
}
