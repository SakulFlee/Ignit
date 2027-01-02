//! `EditorDocument` implementation for unified 2D scene documents.

use std::collections::HashSet;
use std::path::Path;

use ignit_2d::document::{
    Scene2D, Scene2DCamera, Scene2DCameraProjection, Scene2DClipRect, Scene2DCollider,
    Scene2DGroup, Scene2DMotion, Scene2DParent, Scene2DPhysics, Scene2DPhysicsSettings,
    Scene2DShape, Scene2DShapeKind, Scene2DTransform,
};
use ignit_editor::{
    Diagnostic, EditorCommand, EditorDocument, OutlinerItem, PropertyDescriptor, PropertyKind,
    PropertyValue, Selection, Snapshot,
};
use ignit_serialization::DocumentFormat;

use crate::document::{SceneDocument, SceneKind};
use crate::layers;
use crate::overlay::SceneOverlay;

/// Reserved outliner/selection ID for the 2D scene itself.
pub const SCENE_2D_SCENE_ID: &str = "__scene2d_scene";
/// Reserved outliner/selection ID for the 2D scene camera.
pub const SCENE_2D_CAMERA_ID: &str = "__scene2d_camera";
/// Reserved outliner/selection ID for 2D physics world settings.
pub const SCENE_2D_PHYSICS_ID: &str = "__scene2d_physics";

#[derive(Clone, Debug)]
struct Scene2DSnapshot {
    document: SceneDocument,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

/// One editable 2D scene document backed by the unified scene envelope.
///
/// The document wraps a [`SceneDocument`] whose content is [`Scene2D`], so
/// saving writes the canonical unified scene format (including layer
/// references) in the destination path's format. Outliner rows expose shapes
/// plus optional camera and physics rows; properties edit shape geometry,
/// transforms, colors, visibility, z-order, physics declarations, camera
/// projection, and physics world settings. Structural commands add, remove,
/// duplicate, and reorder shapes, and snapshots drive undo/redo through
/// [`ignit_editor::EditorShell`].
#[derive(Clone, Debug)]
pub struct Scene2DEditorDocument {
    document: SceneDocument,
    overlay_base: Option<Scene2D>,
    path: Option<String>,
    title: String,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

impl Scene2DEditorDocument {
    /// Wraps a 2D scene in a unified 2D scene document, assigning unique IDs
    /// to unnamed shapes.
    pub fn new(scene: Scene2D) -> Self {
        let mut document = SceneDocument::scene_2d(scene);
        if let Some(content) = document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        Self {
            document,
            overlay_base: None,
            path: None,
            title: "Untitled 2D Scene".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics: Vec::new(),
        }
    }

    /// Wraps an existing unified scene document, requiring [`SceneKind::Scene2D`].
    pub fn from_document(mut document: SceneDocument) -> Result<Self, String> {
        if document.kind != SceneKind::Scene2D || document.as_scene_2d().is_none() {
            return Err("expected a Scene2D scene document".to_string());
        }
        if let Some(content) = document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        document.validate().map_err(|error| error.to_string())?;
        let mut editor = Self {
            document,
            overlay_base: None,
            path: None,
            title: "Untitled 2D Scene".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics: Vec::new(),
        };
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Wraps a base and effective scene as an overlay-edited document.
    pub fn from_overlay(base: SceneDocument, effective: SceneDocument) -> Result<Self, String> {
        if base.kind != SceneKind::Scene2D || effective.kind != SceneKind::Scene2D {
            return Err("overlay editing requires 2D scene documents".to_string());
        }
        let base_scene = base
            .as_scene_2d()
            .cloned()
            .ok_or_else(|| "base document has no 2D scene".to_string())?;
        SceneOverlay::diff(&base, &base).map_err(|error| error.to_string())?;
        let mut editor = Self::from_document(effective)?;
        editor.overlay_base = Some(base_scene);
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Returns the code-built base when this document saves sparse overlays.
    pub fn overlay_base(&self) -> Option<&Scene2D> {
        self.overlay_base.as_ref()
    }

    /// Computes the sparse overlay between the base and current scene.
    pub fn to_overlay(&self) -> Result<Option<SceneOverlay>, String> {
        let Some(base) = &self.overlay_base else {
            return Ok(None);
        };
        let base_document = SceneDocument::scene_2d(base.clone());
        SceneOverlay::diff(&base_document, &self.document)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Parses a unified scene document source and requires 2D content.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        let document =
            SceneDocument::from_source(source, format).map_err(|error| error.to_string())?;
        Self::from_document(document)
    }

    /// Parses a unified scene document from RON source text.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Loads a scene document from a filesystem or asset-root path.
    ///
    /// Legacy 3D/UI files are rejected after loading because this document
    /// type only edits 2D scenes.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let document = SceneDocument::load(path).map_err(|error| error.to_string())?;
        let mut editor = Self::from_document(document)?;
        editor.set_path(path.to_string_lossy().into_owned());
        Ok(editor)
    }

    /// Borrows the underlying unified scene document.
    pub fn document(&self) -> &SceneDocument {
        &self.document
    }

    /// Ordered layer references attached to this scene.
    pub fn layers(&self) -> &[crate::SceneLayer] {
        &self.document.layers
    }

    /// Adds a visible layer reference for `path`, returning its outliner ID.
    pub fn add_layer(&mut self, path: &str) -> Result<String, String> {
        let layer = layers::layer_for_path(&self.document.layers, path);
        let id = layer.id.clone();
        let mut candidate = self.document.clone();
        candidate.layers.push(layer);
        candidate
            .validate_with_path(self.path.as_deref().unwrap_or(""))
            .map_err(|error| error.to_string())?;
        self.document = candidate;
        let selection = layers::layer_selection_id(&id);
        self.selection = Selection::single(selection.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(selection)
    }

    /// Borrows the 2D scene content.
    pub fn scene(&self) -> &Scene2D {
        self.document
            .as_scene_2d()
            .expect("Scene2DEditorDocument always holds Scene2D content")
    }

    /// Mutable access to the 2D scene content.
    ///
    /// Directly mutating the scene bypasses dirty/revision tracking; prefer
    /// [`EditorDocument::set_property`] and [`EditorDocument::command`] for
    /// shell-integrated edits.
    pub fn scene_mut(&mut self) -> &mut Scene2D {
        self.document
            .as_scene_2d_mut()
            .expect("Scene2DEditorDocument always holds Scene2D content")
    }

    /// Document path loaded from or saved to, if any.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// Updates the document path and tab title.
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
        self.document
            .to_source(format)
            .map_err(|error| error.to_string())
    }

    /// Serializes the unified scene document as canonical RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Index of the selected shape, if a shape is selected.
    pub fn selected_shape(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene().shape_index(id)
    }

    /// The selected shape, if a shape is selected.
    pub fn selected_shape_entry(&self) -> Option<&Scene2DShape> {
        self.scene().shapes.get(self.selected_shape()?)
    }

    /// Index of the selected group, if a group is selected.
    pub fn selected_group(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene()
            .groups
            .iter()
            .position(|group| group.id.as_deref() == Some(id))
    }

    /// The selected group, if a group is selected.
    pub fn selected_group_entry(&self) -> Option<&Scene2DGroup> {
        self.scene().groups.get(self.selected_group()?)
    }

    /// Stable IDs of every selected group, in selection order.
    pub fn selected_group_ids(&self) -> Vec<String> {
        self.selection
            .ids()
            .iter()
            .filter(|id| {
                self.scene()
                    .groups
                    .iter()
                    .any(|group| group.id.as_deref() == Some(id.as_str()))
            })
            .cloned()
            .collect()
    }

    /// Appends a transform group, assigning a unique ID when absent and
    /// selecting it.
    pub fn add_group(&mut self, mut group: Scene2DGroup) -> String {
        let id = match group.id.take().filter(|id| !id.trim().is_empty()) {
            Some(id) if !self.existing_ids().contains(&id) => id,
            _ => self.unique_id("group"),
        };
        group.id = Some(id.clone());
        self.scene_mut().groups.push(group);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    /// Returns the group new items should be parented to.
    ///
    /// A selected group is the insertion target; when a child shape or group
    /// is selected its parent group is used so repeated adds stay inside the
    /// same group.
    pub fn insertion_parent(&self) -> Option<String> {
        let primary = self.selection.primary()?;
        if self
            .scene()
            .groups
            .iter()
            .any(|group| group.id.as_deref() == Some(primary))
        {
            return Some(primary.to_string());
        }
        self.scene().parent_of(primary).map(str::to_string)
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
            .filter(|id| hierarchy_node_exists(self.scene(), id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        for group in &self.scene().groups {
            let Some(id) = group.id.as_deref() else {
                continue;
            };
            if selected.contains(id) || has_ancestor_in(self.scene(), id, &selected) {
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

    /// Reparents selected groups and shapes under `parent`.
    ///
    /// Passing `None` moves them to the scene root. Local transforms are
    /// recomputed so each object keeps its world transform.
    pub fn reparent_selection(&mut self, parent: Option<&str>) -> Result<usize, String> {
        let selected: Vec<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| hierarchy_node_exists(self.scene(), id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err("select a shape or group to move".to_string());
        }
        if let Some(parent) = parent
            && !self
                .scene()
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(parent))
        {
            return Err(format!("parent group '{parent}' does not exist"));
        }
        let mut candidate = self.scene().clone();
        let parent_world = parent.and_then(|parent| self.scene().world_transform(parent));
        for id in &selected {
            let world = self
                .scene()
                .world_transform(id)
                .ok_or_else(|| format!("2D scene node '{id}' does not exist"))?;
            let local = parent_world
                .as_ref()
                .map(|parent_world| ignit_2d::local_transform_from_world(parent_world, &world))
                .unwrap_or(world);
            set_node_local_transform(&mut candidate, id, &local)?;
            candidate.set_parent(id.clone(), parent.map(str::to_string))?;
        }
        *self.scene_mut() = candidate;
        self.touch();
        self.refresh_diagnostics();
        Ok(selected.len())
    }

    /// Wraps the selected groups and shapes in a new parent group.
    ///
    /// World transforms are preserved and the new group becomes the selection.
    pub fn group_selection(&mut self) -> Result<String, String> {
        let selected: HashSet<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| hierarchy_node_exists(self.scene(), id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err("select a shape or group to group".to_string());
        }
        let top: Vec<String> = self
            .selection
            .ids()
            .iter()
            .filter(|id| selected.contains(*id))
            .filter(|id| !has_ancestor_in(self.scene(), id, &selected))
            .cloned()
            .collect();
        let id = self.unique_id("group");
        let mut candidate = self.scene().clone();
        candidate.groups.push(Scene2DGroup {
            id: Some(id.clone()),
            label: Some("Group".to_string()),
            transform: Scene2DTransform::identity(),
        });
        for node in &top {
            let world = self
                .scene()
                .world_transform(node)
                .ok_or_else(|| format!("2D scene node '{node}' does not exist"))?;
            set_node_local_transform(&mut candidate, node, &world)?;
            candidate.set_parent(node.clone(), Some(id.clone()))?;
        }
        *self.scene_mut() = candidate;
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
                self.scene()
                    .groups
                    .iter()
                    .any(|group| group.id.as_deref() == Some(id.as_str()))
            })
            .cloned()
            .collect();
        if groups.is_empty() {
            return Err("select a group to ungroup".to_string());
        }
        groups.sort_by_key(|id| std::cmp::Reverse(hierarchy_depth(self.scene(), id)));
        let mut candidate = self.scene().clone();
        for group_id in &groups {
            let parent = self.scene().parent_of(group_id).map(str::to_string);
            let children: Vec<String> = candidate
                .children_of(group_id)
                .into_iter()
                .map(str::to_string)
                .collect();
            let parent_world = parent
                .as_deref()
                .and_then(|id| self.scene().world_transform(id));
            for child in children {
                let world = self
                    .scene()
                    .world_transform(&child)
                    .ok_or_else(|| format!("2D scene node '{child}' does not exist"))?;
                let local = parent_world
                    .as_ref()
                    .map(|parent_world| ignit_2d::local_transform_from_world(parent_world, &world))
                    .unwrap_or(world);
                set_node_local_transform(&mut candidate, &child, &local)?;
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
        *self.scene_mut() = candidate;
        self.selection = Selection::none();
        self.touch();
        self.refresh_diagnostics();
        Ok(removed)
    }

    /// World transforms of every selected shape or group, keyed by ID.
    pub fn selected_world_transforms(&self) -> Vec<(String, Scene2DTransform)> {
        self.selection
            .ids()
            .iter()
            .filter_map(|id| {
                self.scene()
                    .world_transform(id)
                    .map(|transform| (id.clone(), transform))
            })
            .collect()
    }

    /// Applies desired world transforms to selected shapes and groups, storing
    /// each edit in its local parent space as one undoable document revision.
    pub fn apply_selected_world_transforms(
        &mut self,
        targets: &[(String, Scene2DTransform)],
    ) -> Result<(), String> {
        let mut changed = false;
        for (id, world) in targets {
            if let Some(index) = self
                .scene()
                .shapes
                .iter()
                .position(|shape| shape.id.as_deref() == Some(id.as_str()))
            {
                let parent = self
                    .scene()
                    .parent_of(id)
                    .and_then(|parent| self.scene().world_transform(parent));
                let local = parent
                    .as_ref()
                    .map(|parent| ignit_2d::local_transform_from_world(parent, world))
                    .unwrap_or(*world);
                self.scene_mut().shapes[index].transform = local;
                changed = true;
            } else if let Some(index) = self
                .scene()
                .groups
                .iter()
                .position(|group| group.id.as_deref() == Some(id.as_str()))
            {
                let parent = self
                    .scene()
                    .parent_of(id)
                    .and_then(|parent| self.scene().world_transform(parent));
                let local = parent
                    .as_ref()
                    .map(|parent| ignit_2d::local_transform_from_world(parent, world))
                    .unwrap_or(*world);
                self.scene_mut().groups[index].transform = local;
                changed = true;
            }
        }
        if changed {
            self.touch();
            self.refresh_diagnostics();
        }
        Ok(())
    }

    /// Stable IDs of every selected shape, in selection order.
    pub fn selected_shape_ids(&self) -> Vec<String> {
        self.selection
            .ids()
            .iter()
            .filter(|id| self.scene().shape_index(id).is_some())
            .cloned()
            .collect()
    }

    /// Indices of every selected shape, in selection order.
    pub fn selected_shape_indices(&self) -> Vec<usize> {
        self.selection
            .ids()
            .iter()
            .filter_map(|id| self.scene().shape_index(id))
            .collect()
    }

    /// Stable IDs of every selected layer selection row, in selection order.
    pub fn selected_layer_ids(&self) -> Vec<String> {
        self.selection
            .ids()
            .iter()
            .filter(|id| layers::is_layer_selected(&self.document.layers, id))
            .cloned()
            .collect()
    }

    /// Whether the 2D scene row is selected.
    pub fn is_scene_selected(&self) -> bool {
        self.selection.primary() == Some(SCENE_2D_SCENE_ID)
    }

    /// Whether the 2D camera is selected.
    pub fn is_camera_selected(&self) -> bool {
        self.selection.primary() == Some(SCENE_2D_CAMERA_ID) && self.scene().camera.is_some()
    }

    /// Whether 2D physics world settings are selected.
    pub fn is_physics_selected(&self) -> bool {
        self.selection.primary() == Some(SCENE_2D_PHYSICS_ID) && self.scene().physics.is_some()
    }

    /// Creates and selects a default orthographic 2D camera when the scene has
    /// none, and returns the camera row ID.
    ///
    /// When a camera already exists this selects the existing camera without
    /// changing the document.
    pub fn add_camera(&mut self) -> String {
        if self.scene().camera.is_none() {
            self.scene_mut().camera = Some(Scene2DCamera::orthographic_at([0.0, 0.0], 100.0));
            self.touch();
            self.refresh_diagnostics();
        }
        self.selection = Selection::single(SCENE_2D_CAMERA_ID);
        SCENE_2D_CAMERA_ID.to_string()
    }

    /// Creates and selects default 2D physics world settings when the scene
    /// has none, and returns the physics row ID.
    ///
    /// When physics settings already exist this selects the existing row
    /// without changing the document.
    pub fn add_physics_settings(&mut self) -> String {
        if self.scene().physics.is_none() {
            self.scene_mut().physics = Some(Scene2DPhysicsSettings::default());
            self.touch();
            self.refresh_diagnostics();
        }
        self.selection = Selection::single(SCENE_2D_PHYSICS_ID);
        SCENE_2D_PHYSICS_ID.to_string()
    }

    /// Adds a shape, assigning a unique ID when absent or duplicated, selects
    /// it, and returns its ID.
    pub fn add_shape(&mut self, mut shape: Scene2DShape) -> String {
        let id = match shape.id.take().filter(|id| !id.trim().is_empty()) {
            Some(id) if !self.existing_ids().contains(&id) => id,
            _ => self.unique_id("shape"),
        };
        shape.id = Some(id.clone());
        self.scene_mut().shapes.push(shape);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    /// Adds a shape at a world transform, optionally parented under a group.
    ///
    /// The stored shape transform is converted into the parent's local space
    /// so the shape appears at `shape.transform` in world space.
    pub fn add_shape_in_parent(
        &mut self,
        mut shape: Scene2DShape,
        parent: Option<&str>,
    ) -> Result<String, String> {
        if let Some(parent) = parent
            && !self
                .scene()
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(parent))
        {
            return Err(format!("parent group '{parent}' does not exist"));
        }
        let world = shape.transform;
        shape.transform = parent
            .and_then(|parent| self.scene().world_transform(parent))
            .map(|parent_world| ignit_2d::local_transform_from_world(&parent_world, &world))
            .unwrap_or(world);
        let id = self.add_shape(shape);
        if let Some(parent) = parent {
            self.scene_mut().set_parent(&id, Some(parent))?;
            self.refresh_diagnostics();
        }
        Ok(id)
    }

    fn existing_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        ids.insert(SCENE_2D_SCENE_ID.to_string());
        ids.insert(SCENE_2D_CAMERA_ID.to_string());
        ids.insert(SCENE_2D_PHYSICS_ID.to_string());
        for group in &self.scene().groups {
            if let Some(id) = &group.id {
                ids.insert(id.clone());
            }
        }
        for shape in &self.scene().shapes {
            if let Some(id) = &shape.id {
                ids.insert(id.clone());
            }
        }
        ids
    }

    fn unique_id(&self, base: &str) -> String {
        let ids = self.existing_ids();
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

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.dirty = true;
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics.clear();
        if let Err(message) = self.document.validate() {
            self.diagnostics
                .push(Diagnostic::error(message.to_string()));
        }
        if let Some(path) = self.path.as_deref()
            && let Err(message) = self.document.validate_with_path(path)
        {
            self.diagnostics
                .push(Diagnostic::error(message.to_string()));
        }
    }

    fn rename_selected_shape(&mut self, to: &str) -> Result<(), String> {
        let index = self
            .selected_shape()
            .ok_or_else(|| "no shape selected".to_string())?;
        let old = self.scene().shapes[index].id.clone().unwrap_or_default();
        self.rename_node(&old, to, false)
    }

    fn rename_selected_group(&mut self, to: &str) -> Result<(), String> {
        let index = self
            .selected_group()
            .ok_or_else(|| "no group selected".to_string())?;
        let old = self.scene().groups[index].id.clone().unwrap_or_default();
        self.rename_node(&old, to, true)
    }

    fn rename_node(&mut self, old: &str, to: &str, group: bool) -> Result<(), String> {
        let to = to.trim();
        if to.is_empty() {
            return Err("scene ID cannot be empty".to_string());
        }
        if to == SCENE_2D_SCENE_ID || to == SCENE_2D_CAMERA_ID || to == SCENE_2D_PHYSICS_ID {
            return Err(format!("scene ID '{to}' is reserved"));
        }
        if to != old
            && self
                .scene()
                .groups
                .iter()
                .any(|entry| entry.id.as_deref() == Some(to))
            || (to != old
                && self
                    .scene()
                    .shapes
                    .iter()
                    .any(|entry| entry.id.as_deref() == Some(to)))
        {
            return Err(format!("duplicate scene ID '{to}'"));
        }
        if group {
            let index = self
                .scene()
                .groups
                .iter()
                .position(|entry| entry.id.as_deref() == Some(old))
                .ok_or_else(|| format!("group '{old}' does not exist"))?;
            self.scene_mut().groups[index].id = Some(to.to_string());
        } else {
            let index = self
                .scene()
                .shapes
                .iter()
                .position(|entry| entry.id.as_deref() == Some(old))
                .ok_or_else(|| format!("shape '{old}' does not exist"))?;
            self.scene_mut().shapes[index].id = Some(to.to_string());
        }
        for relationship in &mut self.scene_mut().parents {
            if relationship.child == old {
                relationship.child = to.to_string();
            }
            if relationship.parent == old {
                relationship.parent = to.to_string();
            }
        }
        let ids: Vec<String> = self
            .selection
            .ids()
            .iter()
            .map(|id| {
                if id == old {
                    to.to_string()
                } else {
                    id.clone()
                }
            })
            .collect();
        if ids.is_empty() {
            self.selection = Selection::single(to);
        } else {
            let mut next = Selection::multiple(ids);
            next.set_primary(Some(to.to_string()));
            self.selection = next;
        }
        Ok(())
    }

    fn shape_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let shape = &self.scene().shapes[index];
        let id = shape.id.clone().unwrap_or_default();
        out.push(text_property("scene2d.id", "ID", "Identity", id.clone()));
        out.push(text_property(
            "scene2d.label",
            "Label",
            "Identity",
            shape.label.clone().unwrap_or_default(),
        ));
        out.push(text_property(
            "scene2d.parent",
            "Parent",
            "Hierarchy",
            self.scene().parent_of(&id).unwrap_or_default().to_string(),
        ));
        out.push(choice_property(
            "scene2d.shape.kind",
            "Shape",
            "Shape",
            shape.shape.label(),
            ["Rect", "Triangle", "Circle", "Polygon"],
        ));
        if let Scene2DShapeKind::Polygon { edges } = shape.shape {
            out.push(PropertyDescriptor::new(
                "scene2d.shape.polygon_edges",
                "Edges",
                "Shape",
                PropertyValue::Integer(i64::from(edges)),
                PropertyKind::Integer {
                    min: Some(3),
                    max: None,
                },
            ));
        }
        out.push(number_property(
            "scene2d.size.x",
            "Width",
            "Shape",
            f64::from(shape.size[0]),
        ));
        out.push(number_property(
            "scene2d.size.y",
            "Height",
            "Shape",
            f64::from(shape.size[1]),
        ));
        out.push(bounded_number_property(
            "scene2d.pivot.x",
            "Pivot X",
            "Shape",
            f64::from(shape.pivot[0]),
            0.0,
            1.0,
            0.05,
        ));
        out.push(bounded_number_property(
            "scene2d.pivot.y",
            "Pivot Y",
            "Shape",
            f64::from(shape.pivot[1]),
            0.0,
            1.0,
            0.05,
        ));
        out.push(number_property(
            "scene2d.position.x",
            "X",
            "Transform",
            f64::from(shape.transform.position[0]),
        ));
        out.push(number_property(
            "scene2d.position.y",
            "Y",
            "Transform",
            f64::from(shape.transform.position[1]),
        ));
        out.push(number_property(
            "scene2d.rotation",
            "Rotation",
            "Transform",
            f64::from(shape.transform.rotation_degrees()),
        ));
        out.push(number_property(
            "scene2d.scale.x",
            "Scale X",
            "Transform",
            f64::from(shape.transform.scale[0]),
        ));
        out.push(number_property(
            "scene2d.scale.y",
            "Scale Y",
            "Transform",
            f64::from(shape.transform.scale[1]),
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.color",
            "Color",
            "Appearance",
            PropertyValue::Color(shape.color),
            PropertyKind::Color,
        ));
        out.push(number_property(
            "scene2d.z",
            "Z order",
            "Appearance",
            f64::from(shape.z),
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.visible",
            "Visible",
            "Appearance",
            PropertyValue::Bool(shape.visible),
            PropertyKind::Bool,
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.clip.enabled",
            "Clip",
            "Appearance",
            PropertyValue::Bool(shape.clip.is_some()),
            PropertyKind::Bool,
        ));
        if let Some(clip) = shape.clip {
            for (axis, index) in [("x", 0), ("y", 1)] {
                out.push(number_property(
                    format!("scene2d.clip.min.{axis}"),
                    "Clip min",
                    "Appearance",
                    f64::from(clip.min[index]),
                ));
                out.push(number_property(
                    format!("scene2d.clip.max.{axis}"),
                    "Clip max",
                    "Appearance",
                    f64::from(clip.max[index]),
                ));
            }
        }
        out.push(PropertyDescriptor::new(
            "scene2d.physics.enabled",
            "Physics",
            "Physics",
            PropertyValue::Bool(shape.physics.is_some()),
            PropertyKind::Bool,
        ));
        if let Some(physics) = &shape.physics {
            out.push(choice_property(
                "scene2d.physics.motion",
                "Motion",
                "Physics",
                motion_label(physics.motion),
                ["Static", "Dynamic", "Kinematic"],
            ));
            out.push(number_property(
                "scene2d.physics.gravity_scale",
                "Gravity scale",
                "Physics",
                f64::from(physics.gravity_scale),
            ));
            out.push(number_property(
                "scene2d.physics.linear_damping",
                "Linear damping",
                "Physics",
                f64::from(physics.linear_damping),
            ));
            out.push(number_property(
                "scene2d.physics.angular_damping",
                "Angular damping",
                "Physics",
                f64::from(physics.angular_damping),
            ));
            out.push(PropertyDescriptor::new(
                "scene2d.physics.sensor",
                "Sensor",
                "Physics",
                PropertyValue::Bool(physics.sensor),
                PropertyKind::Bool,
            ));
            out.push(number_property(
                "scene2d.physics.friction",
                "Friction",
                "Physics",
                f64::from(physics.friction),
            ));
            out.push(bounded_number_property(
                "scene2d.physics.restitution",
                "Restitution",
                "Physics",
                f64::from(physics.restitution),
                0.0,
                1.0,
                0.05,
            ));
            out.push(choice_property(
                "scene2d.physics.collider",
                "Collider",
                "Physics",
                collider_label(&physics.collider),
                ["Auto", "Cuboid", "Ball", "ConvexPolygon"],
            ));
            match &physics.collider {
                Scene2DCollider::Auto => {}
                Scene2DCollider::Cuboid { half_extents } => {
                    out.push(number_property(
                        "scene2d.physics.collider.cuboid.half_extents.x",
                        "Half extent X",
                        "Physics",
                        f64::from(half_extents[0]),
                    ));
                    out.push(number_property(
                        "scene2d.physics.collider.cuboid.half_extents.y",
                        "Half extent Y",
                        "Physics",
                        f64::from(half_extents[1]),
                    ));
                }
                Scene2DCollider::Ball { radius } => {
                    out.push(number_property(
                        "scene2d.physics.collider.ball.radius",
                        "Ball radius",
                        "Physics",
                        f64::from(*radius),
                    ));
                }
                Scene2DCollider::ConvexPolygon { points } => {
                    out.push(text_property(
                        "scene2d.physics.collider.convex.points",
                        "Points",
                        "Physics",
                        format_convex_points(points),
                    ));
                }
            }
            out.push(PropertyDescriptor::new(
                "scene2d.physics.contact_force_threshold.enabled",
                "Contact threshold",
                "Physics",
                PropertyValue::Bool(physics.contact_force_threshold.is_some()),
                PropertyKind::Bool,
            ));
            if let Some(threshold) = physics.contact_force_threshold {
                out.push(number_property(
                    "scene2d.physics.contact_force_threshold",
                    "Force threshold",
                    "Physics",
                    f64::from(threshold),
                ));
            }
        }
    }

    fn group_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let group = &self.scene().groups[index];
        let id = group.id.clone().unwrap_or_default();
        out.push(text_property("scene2d.id", "ID", "Identity", id.clone()));
        out.push(text_property(
            "scene2d.label",
            "Label",
            "Identity",
            group.label.clone().unwrap_or_default(),
        ));
        out.push(text_property(
            "scene2d.parent",
            "Parent",
            "Hierarchy",
            self.scene().parent_of(&id).unwrap_or_default().to_string(),
        ));
        out.push(number_property(
            "scene2d.position.x",
            "X",
            "Transform",
            f64::from(group.transform.position[0]),
        ));
        out.push(number_property(
            "scene2d.position.y",
            "Y",
            "Transform",
            f64::from(group.transform.position[1]),
        ));
        out.push(number_property(
            "scene2d.rotation",
            "Rotation",
            "Transform",
            f64::from(group.transform.rotation_degrees()),
        ));
        out.push(number_property(
            "scene2d.scale.x",
            "Scale X",
            "Transform",
            f64::from(group.transform.scale[0]),
        ));
        out.push(number_property(
            "scene2d.scale.y",
            "Scale Y",
            "Transform",
            f64::from(group.transform.scale[1]),
        ));
    }

    fn scene_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let background = self.scene().background;
        out.push(PropertyDescriptor::new(
            "scene2d.background.enabled",
            "Background",
            "Scene",
            PropertyValue::Bool(background.is_some()),
            PropertyKind::Bool,
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.background",
            "Background color",
            "Scene",
            PropertyValue::Color(background.unwrap_or([0.08, 0.09, 0.11, 1.0])),
            PropertyKind::Color,
        ));
    }

    fn camera_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(camera) = &self.scene().camera else {
            return;
        };
        let projection = match camera.projection {
            Scene2DCameraProjection::Orthographic { .. } => "Orthographic",
            Scene2DCameraProjection::Perspective { .. } => "Perspective",
        };
        out.push(choice_property(
            "scene2d.camera.projection",
            "Projection",
            "Camera",
            projection,
            ["Orthographic", "Perspective"],
        ));
        match &camera.projection {
            Scene2DCameraProjection::Orthographic {
                eye,
                zoom,
                near,
                far,
            } => {
                out.push(number_property(
                    "scene2d.camera.eye.x",
                    "Eye X",
                    "Camera",
                    f64::from(eye[0]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.y",
                    "Eye Y",
                    "Camera",
                    f64::from(eye[1]),
                ));
                out.push(number_property(
                    "scene2d.camera.zoom",
                    "Zoom",
                    "Camera",
                    f64::from(*zoom),
                ));
                out.push(number_property(
                    "scene2d.camera.near",
                    "Near",
                    "Camera",
                    f64::from(*near),
                ));
                out.push(number_property(
                    "scene2d.camera.far",
                    "Far",
                    "Camera",
                    f64::from(*far),
                ));
            }
            Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            } => {
                out.push(number_property(
                    "scene2d.camera.eye.x",
                    "Eye X",
                    "Camera",
                    f64::from(eye[0]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.y",
                    "Eye Y",
                    "Camera",
                    f64::from(eye[1]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.z",
                    "Eye Z",
                    "Camera",
                    f64::from(eye[2]),
                ));
                out.push(number_property(
                    "scene2d.camera.fov_degrees",
                    "FOV",
                    "Camera",
                    f64::from(*fov_degrees),
                ));
                out.push(number_property(
                    "scene2d.camera.near",
                    "Near",
                    "Camera",
                    f64::from(*near),
                ));
                out.push(number_property(
                    "scene2d.camera.far",
                    "Far",
                    "Camera",
                    f64::from(*far),
                ));
            }
        }
    }

    fn physics_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(physics) = &self.scene().physics else {
            return;
        };
        out.push(number_property(
            "scene2d.physics.gravity.x",
            "Gravity X",
            "Physics World",
            f64::from(physics.gravity[0]),
        ));
        out.push(number_property(
            "scene2d.physics.gravity.y",
            "Gravity Y",
            "Physics World",
            f64::from(physics.gravity[1]),
        ));
        out.push(number_property(
            "scene2d.physics.rate_hz",
            "Rate (Hz)",
            "Physics World",
            f64::from(physics.rate_hz),
        ));
        out.push(number_property(
            "scene2d.physics.pixels_per_meter",
            "Pixels / metre",
            "Physics World",
            f64::from(physics.pixels_per_meter),
        ));
    }

    fn set_shape_property(
        &mut self,
        index: usize,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        match id {
            "scene2d.id" => {
                let to = value.text().unwrap_or_default().to_string();
                let current = self.scene().shapes[index].id.clone().unwrap_or_default();
                if to != current {
                    self.selection = Selection::single(current);
                    self.rename_selected_shape(&to)?;
                }
            }
            "scene2d.label" => {
                let text = value.text().unwrap_or_default().to_string();
                self.scene_mut().shapes[index].label = (!text.is_empty()).then_some(text);
            }
            "scene2d.parent" => {
                let child = self.scene().shapes[index].id.clone().unwrap_or_default();
                self.set_parent_property(&child, value)?;
            }
            "scene2d.shape.kind" => {
                let shape = &mut self.scene_mut().shapes[index];
                shape.shape = match value.text().unwrap_or_default() {
                    "Rect" | "rect" => Scene2DShapeKind::Rect,
                    "Triangle" | "triangle" => Scene2DShapeKind::Triangle,
                    "Circle" | "circle" => Scene2DShapeKind::Circle,
                    "Polygon" | "polygon" => {
                        let edges = match shape.shape {
                            Scene2DShapeKind::Polygon { edges } => edges,
                            _ => 6,
                        };
                        Scene2DShapeKind::Polygon { edges }
                    }
                    other => return Err(format!("unknown 2D shape kind '{other}'")),
                };
            }
            "scene2d.shape.polygon_edges" => {
                let edges = value
                    .integer()
                    .map(|edges| edges.max(3) as u32)
                    .ok_or_else(|| "expected an integer".to_string())?;
                let shape = &mut self.scene_mut().shapes[index];
                match &mut shape.shape {
                    Scene2DShapeKind::Polygon { edges: current } => *current = edges,
                    _ => return Err("polygon edges require a Polygon shape".to_string()),
                }
            }
            "scene2d.size.x" => self.scene_mut().shapes[index].size[0] = number()?.max(0.0),
            "scene2d.size.y" => self.scene_mut().shapes[index].size[1] = number()?.max(0.0),
            "scene2d.pivot.x" => {
                self.scene_mut().shapes[index].pivot[0] = number()?.clamp(0.0, 1.0)
            }
            "scene2d.pivot.y" => {
                self.scene_mut().shapes[index].pivot[1] = number()?.clamp(0.0, 1.0)
            }
            "scene2d.clip.enabled" => {
                let enabled = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                let shape = &mut self.scene_mut().shapes[index];
                if enabled {
                    if shape.clip.is_none() {
                        let half_x = shape.size[0] * 0.5;
                        let half_y = shape.size[1] * 0.5;
                        shape.clip = Some(Scene2DClipRect {
                            min: [
                                shape.transform.position[0] - half_x,
                                shape.transform.position[1] - half_y,
                            ],
                            max: [
                                shape.transform.position[0] + half_x,
                                shape.transform.position[1] + half_y,
                            ],
                        });
                    }
                } else {
                    shape.clip = None;
                }
            }
            "scene2d.clip.min.x" | "scene2d.clip.min.y" | "scene2d.clip.max.x"
            | "scene2d.clip.max.y" => {
                let shape = &mut self.scene_mut().shapes[index];
                let mut clip = *shape.clip.as_ref().ok_or("shape has no clip rectangle")?;
                let value = number()?;
                match id {
                    "scene2d.clip.min.x" => clip.min[0] = value,
                    "scene2d.clip.min.y" => clip.min[1] = value,
                    "scene2d.clip.max.x" => clip.max[0] = value,
                    "scene2d.clip.max.y" => clip.max[1] = value,
                    _ => unreachable!(),
                }
                if clip.min[0] > clip.max[0] || clip.min[1] > clip.max[1] {
                    return Err("clip minimum must not exceed clip maximum".to_string());
                }
                shape.clip = Some(clip);
            }
            "scene2d.position.x" => {
                self.scene_mut().shapes[index].transform.position[0] = number()?
            }
            "scene2d.position.y" => {
                self.scene_mut().shapes[index].transform.position[1] = number()?
            }
            "scene2d.rotation" => {
                let degrees = value
                    .number()
                    .ok_or_else(|| "expected a number".to_string())?
                    as f32;
                self.scene_mut().shapes[index]
                    .transform
                    .set_rotation_degrees(degrees);
            }
            "scene2d.scale.x" => self.scene_mut().shapes[index].transform.scale[0] = number()?,
            "scene2d.scale.y" => self.scene_mut().shapes[index].transform.scale[1] = number()?,
            "scene2d.color" => {
                let color = value
                    .color()
                    .ok_or_else(|| "expected a color".to_string())?;
                self.scene_mut().shapes[index].color = color;
            }
            "scene2d.z" => self.scene_mut().shapes[index].z = number()?,
            "scene2d.visible" => {
                let visible = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                self.scene_mut().shapes[index].visible = visible;
            }
            "scene2d.physics.enabled" => {
                let enabled = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                let shape = &mut self.scene_mut().shapes[index];
                if enabled {
                    if shape.physics.is_none() {
                        shape.physics = Some(Scene2DPhysics::default());
                    }
                } else {
                    shape.physics = None;
                }
            }
            id if id.starts_with("scene2d.physics.") => {
                let shape = &mut self.scene_mut().shapes[index];
                let shape_size = shape.size;
                let physics = shape.physics.get_or_insert_with(Scene2DPhysics::default);
                match id {
                    "scene2d.physics.motion" => {
                        physics.motion = match value.text().unwrap_or_default() {
                            "Static" | "static" => Scene2DMotion::Static,
                            "Dynamic" | "dynamic" => Scene2DMotion::Dynamic,
                            "Kinematic" | "kinematic" => Scene2DMotion::Kinematic,
                            other => return Err(format!("unknown 2D motion kind '{other}'")),
                        };
                    }
                    "scene2d.physics.gravity_scale" => physics.gravity_scale = number()?,
                    "scene2d.physics.linear_damping" => physics.linear_damping = number()?.max(0.0),
                    "scene2d.physics.angular_damping" => {
                        physics.angular_damping = number()?.max(0.0)
                    }
                    "scene2d.physics.sensor" => {
                        physics.sensor = value
                            .bool()
                            .ok_or_else(|| "expected a boolean".to_string())?;
                    }
                    "scene2d.physics.friction" => physics.friction = number()?.max(0.0),
                    "scene2d.physics.restitution" => {
                        physics.restitution = number()?.clamp(0.0, 1.0)
                    }
                    "scene2d.physics.collider" => {
                        let collider = match value.text().unwrap_or_default() {
                            "Auto" | "auto" => Scene2DCollider::Auto,
                            "Cuboid" | "cuboid" => Scene2DCollider::Cuboid {
                                half_extents: [
                                    (shape_size[0].abs() * 0.5).max(0.001),
                                    (shape_size[1].abs() * 0.5).max(0.001),
                                ],
                            },
                            "Ball" | "ball" => Scene2DCollider::Ball {
                                radius: (shape_size[0].abs().min(shape_size[1].abs()) * 0.5)
                                    .max(0.001),
                            },
                            "ConvexPolygon" | "convexpolygon" => Scene2DCollider::ConvexPolygon {
                                points: rectangle_points(shape_size),
                            },
                            other => return Err(format!("unknown 2D collider kind '{other}'")),
                        };
                        physics.collider = collider;
                    }
                    "scene2d.physics.collider.cuboid.half_extents.x"
                    | "scene2d.physics.collider.cuboid.half_extents.y" => {
                        let value = number()?;
                        if value <= 0.0 {
                            return Err("collider half extent must be positive".to_string());
                        }
                        let Scene2DCollider::Cuboid { half_extents } = &mut physics.collider else {
                            return Err("cuboid properties require a Cuboid collider".to_string());
                        };
                        if id.ends_with(".x") {
                            half_extents[0] = value;
                        } else {
                            half_extents[1] = value;
                        }
                    }
                    "scene2d.physics.collider.ball.radius" => {
                        let value = number()?;
                        if value <= 0.0 {
                            return Err("ball radius must be positive".to_string());
                        }
                        let Scene2DCollider::Ball { radius } = &mut physics.collider else {
                            return Err("radius requires a Ball collider".to_string());
                        };
                        *radius = value;
                    }
                    "scene2d.physics.collider.convex.points" => {
                        let points = parse_convex_points(value.text().unwrap_or_default())?;
                        let Scene2DCollider::ConvexPolygon { points: current } =
                            &mut physics.collider
                        else {
                            return Err(
                                "convex points require a ConvexPolygon collider".to_string()
                            );
                        };
                        *current = points;
                    }
                    "scene2d.physics.contact_force_threshold.enabled" => {
                        let enabled = value
                            .bool()
                            .ok_or_else(|| "expected a boolean".to_string())?;
                        if enabled {
                            if physics.contact_force_threshold.is_none() {
                                physics.contact_force_threshold = Some(1.0);
                            }
                        } else {
                            physics.contact_force_threshold = None;
                        }
                    }
                    "scene2d.physics.contact_force_threshold" => {
                        physics.contact_force_threshold = Some(number()?.max(0.0));
                    }
                    _ => return Ok(false),
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_parent_property(&mut self, child: &str, value: &PropertyValue) -> Result<(), String> {
        let parent = value.text().unwrap_or_default().trim().to_string();
        let parent = (!parent.is_empty()).then_some(parent);
        self.scene_mut().set_parent(child, parent)?;
        Ok(())
    }

    fn set_group_property(
        &mut self,
        index: usize,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        match id {
            "scene2d.id" => {
                let to = value.text().unwrap_or_default().to_string();
                let current = self.scene().groups[index].id.clone().unwrap_or_default();
                if to != current {
                    self.selection = Selection::single(current);
                    self.rename_selected_group(&to)?;
                }
            }
            "scene2d.label" => {
                let text = value.text().unwrap_or_default().to_string();
                self.scene_mut().groups[index].label = (!text.is_empty()).then_some(text);
            }
            "scene2d.parent" => {
                let child = self.scene().groups[index].id.clone().unwrap_or_default();
                self.set_parent_property(&child, value)?;
            }
            "scene2d.position.x" => {
                self.scene_mut().groups[index].transform.position[0] = number()?
            }
            "scene2d.position.y" => {
                self.scene_mut().groups[index].transform.position[1] = number()?
            }
            "scene2d.rotation" => {
                let degrees = value
                    .number()
                    .ok_or_else(|| "expected a number".to_string())?
                    as f32;
                self.scene_mut().groups[index]
                    .transform
                    .set_rotation_degrees(degrees);
            }
            "scene2d.scale.x" => self.scene_mut().groups[index].transform.scale[0] = number()?,
            "scene2d.scale.y" => self.scene_mut().groups[index].transform.scale[1] = number()?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_camera_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        let camera = self
            .scene_mut()
            .camera
            .as_mut()
            .ok_or_else(|| "no 2D camera".to_string())?;
        match id {
            "scene2d.camera.projection" => {
                let target = value.text().unwrap_or_default();
                match (&camera.projection, target) {
                    (Scene2DCameraProjection::Orthographic { .. }, "Orthographic")
                    | (Scene2DCameraProjection::Perspective { .. }, "Perspective") => {}
                    (
                        Scene2DCameraProjection::Orthographic { eye, near, far, .. },
                        "Perspective",
                    ) => {
                        camera.projection = Scene2DCameraProjection::Perspective {
                            eye: [eye[0], eye[1], 0.0],
                            fov_degrees: 45.0,
                            near: *near,
                            far: *far,
                        };
                    }
                    (
                        Scene2DCameraProjection::Perspective { eye, near, far, .. },
                        "Orthographic",
                    ) => {
                        camera.projection = Scene2DCameraProjection::Orthographic {
                            eye: [eye[0], eye[1]],
                            zoom: 1.0,
                            near: *near,
                            far: *far,
                        };
                    }
                    _ => return Err(format!("unknown 2D camera projection '{target}'")),
                }
            }
            _ => match &mut camera.projection {
                Scene2DCameraProjection::Orthographic {
                    eye,
                    zoom,
                    near,
                    far,
                } => match id {
                    "scene2d.camera.eye.x" => eye[0] = number()?,
                    "scene2d.camera.eye.y" => eye[1] = number()?,
                    "scene2d.camera.zoom" => *zoom = number()?.max(f32::EPSILON),
                    "scene2d.camera.near" => *near = number()?,
                    "scene2d.camera.far" => *far = number()?,
                    _ => return Ok(false),
                },
                Scene2DCameraProjection::Perspective {
                    eye,
                    fov_degrees,
                    near,
                    far,
                } => match id {
                    "scene2d.camera.eye.x" => eye[0] = number()?,
                    "scene2d.camera.eye.y" => eye[1] = number()?,
                    "scene2d.camera.eye.z" => eye[2] = number()?,
                    "scene2d.camera.fov_degrees" => *fov_degrees = number()?,
                    "scene2d.camera.near" => *near = number()?,
                    "scene2d.camera.far" => *far = number()?,
                    _ => return Ok(false),
                },
            },
        }
        Ok(true)
    }

    fn set_scene_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        match id {
            "scene2d.background.enabled" => {
                let enabled = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                let scene = self.scene_mut();
                if enabled {
                    if scene.background.is_none() {
                        scene.background = Some([0.08, 0.09, 0.11, 1.0]);
                    }
                } else {
                    scene.background = None;
                }
            }
            "scene2d.background" => {
                let color = value
                    .color()
                    .ok_or_else(|| "expected a color".to_string())?;
                self.scene_mut().background = Some(color);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_physics_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        let physics = self
            .scene_mut()
            .physics
            .as_mut()
            .ok_or_else(|| "no 2D physics settings".to_string())?;
        match id {
            "scene2d.physics.gravity.x" => physics.gravity[0] = number()?,
            "scene2d.physics.gravity.y" => physics.gravity[1] = number()?,
            "scene2d.physics.rate_hz" => physics.rate_hz = number()?.max(f32::EPSILON),
            "scene2d.physics.pixels_per_meter" => {
                physics.pixels_per_meter = number()?.max(f32::EPSILON)
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl EditorDocument for Scene2DEditorDocument {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn kind(&self) -> &'static str {
        "scene_2d"
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::new(Scene2DSnapshot {
            document: self.document.clone(),
            selection: self.selection.clone(),
            revision: self.revision,
            dirty: self.dirty,
            diagnostics: self.diagnostics.clone(),
        })
    }

    fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
        let snapshot = snapshot
            .get::<Scene2DSnapshot>()
            .ok_or("snapshot does not belong to a 2D scene document")?;
        if snapshot.document.kind != SceneKind::Scene2D || snapshot.document.as_scene_2d().is_none()
        {
            return Err("snapshot does not contain Scene2D content".to_string());
        }
        self.document = snapshot.document;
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
        if let Some(content) = self.document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        let format = DocumentFormat::from_path(path);
        let source = if let Some(overlay) = self.to_overlay()? {
            overlay
                .to_source(format)
                .map_err(|error| error.to_string())?
        } else {
            self.to_source(format)?
        };
        ignit_editor::atomic_write(Path::new(path), &source).map_err(|error| {
            let message = format!("saving '{path}' failed: {error}");
            self.diagnostics.push(Diagnostic::error(message.clone()));
            message
        })?;
        self.set_path(path);
        self.refresh_diagnostics();
        Ok(())
    }

    fn outliner(&self) -> Vec<OutlinerItem> {
        let mut items = vec![OutlinerItem::new(SCENE_2D_SCENE_ID, "[scene] 2D scene", 0)];
        let mut visited = HashSet::new();
        for group in &self.scene().groups {
            let Some(id) = group.id.as_deref() else {
                continue;
            };
            if self
                .scene()
                .parent_of(id)
                .is_some_and(|parent| self.scene().node_exists(parent))
            {
                continue;
            }
            push_hierarchy_node(&mut items, self.scene(), id, 1, &mut visited);
        }
        for shape in &self.scene().shapes {
            let Some(id) = shape.id.as_deref() else {
                continue;
            };
            if self
                .scene()
                .parent_of(id)
                .is_some_and(|parent| self.scene().node_exists(parent))
            {
                continue;
            }
            push_hierarchy_node(&mut items, self.scene(), id, 1, &mut visited);
        }
        for group in &self.scene().groups {
            if let Some(id) = group.id.as_deref()
                && !visited.contains(id)
            {
                push_hierarchy_node(&mut items, self.scene(), id, 1, &mut visited);
            }
        }
        for shape in &self.scene().shapes {
            if let Some(id) = shape.id.as_deref()
                && !visited.contains(id)
            {
                push_hierarchy_node(&mut items, self.scene(), id, 1, &mut visited);
            }
        }
        if self.scene().camera.is_some() {
            items.push(OutlinerItem::new(
                SCENE_2D_CAMERA_ID,
                "[camera] 2D camera",
                0,
            ));
        }
        if self.scene().physics.is_some() {
            items.push(OutlinerItem::new(
                SCENE_2D_PHYSICS_ID,
                "[physics] 2D physics",
                0,
            ));
        }
        if !self.document.layers.is_empty() {
            items.extend(layers::outliner_items(&self.document.layers));
        }
        for item in &mut items {
            item.is_last = false;
        }
        if let Some(last) = items.last_mut() {
            last.is_last = true;
        }
        items
    }

    fn selection(&self) -> Selection {
        self.selection.clone()
    }

    fn set_selection(&mut self, selection: Selection) {
        let primary = selection.primary().map(str::to_string);
        let mut ids = Vec::new();
        for id in selection.ids() {
            let valid = layers::is_layer_selected(&self.document.layers, id)
                || self.scene().shape_index(id).is_some()
                || self
                    .scene()
                    .groups
                    .iter()
                    .any(|group| group.id.as_deref() == Some(id.as_str()))
                || id == SCENE_2D_SCENE_ID
                || (id == SCENE_2D_CAMERA_ID && self.scene().camera.is_some())
                || (id == SCENE_2D_PHYSICS_ID && self.scene().physics.is_some());
            if valid && !ids.iter().any(|candidate| candidate == id) {
                ids.push(id.clone());
            }
        }
        if ids.is_empty() {
            self.selection = Selection::none();
            return;
        }
        let mut normalized = Selection::multiple(ids);
        if let Some(primary) = primary
            && normalized.contains(&primary)
        {
            normalized.set_primary(Some(primary));
        }
        self.selection = normalized;
    }

    fn properties(&self) -> Vec<PropertyDescriptor> {
        let mut properties = Vec::new();
        if let Some(selection) = self.selection.primary()
            && let Some(layer) = layers::selected_layer(&self.document.layers, selection)
        {
            return layers::properties(layer);
        }
        if self.is_scene_selected() {
            self.scene_properties(&mut properties);
        } else if self.is_camera_selected() {
            self.camera_properties(&mut properties);
        } else if self.is_physics_selected() {
            self.physics_properties(&mut properties);
        } else if let Some(index) = self.selected_group() {
            self.group_properties(index, &mut properties);
        } else if let Some(index) = self.selected_shape() {
            self.shape_properties(index, &mut properties);
        }
        properties
    }

    fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        if let Some(selection) = self.selection.primary().map(str::to_string) {
            let renamed_id =
                (id == "layer.id").then(|| value.text().unwrap_or_default().trim().to_string());
            if layers::set_property(&mut self.document.layers, &selection, id, &value)? {
                if let Some(new_id) = renamed_id {
                    self.selection = Selection::single(layers::layer_selection_id(&new_id));
                }
                self.touch();
                self.refresh_diagnostics();
                return Ok(());
            }
        }
        if is_transform_property(id) {
            let shape_indices = self.selected_shape_indices();
            let group_indices: Vec<usize> = self
                .selection
                .ids()
                .iter()
                .filter_map(|id| {
                    self.scene()
                        .groups
                        .iter()
                        .position(|group| group.id.as_deref() == Some(id.as_str()))
                })
                .collect();
            if !shape_indices.is_empty() || !group_indices.is_empty() {
                let mut candidate = self.clone();
                let mut handled = false;
                for index in shape_indices {
                    if candidate.set_shape_property(index, id, &value)? {
                        handled = true;
                    }
                }
                for index in group_indices {
                    if candidate.set_group_property(index, id, &value)? {
                        handled = true;
                    }
                }
                if handled {
                    self.document = candidate.document;
                    self.selection = candidate.selection;
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
            }
        }
        let handled = if self.is_scene_selected() {
            self.set_scene_property(id, &value)?
        } else if self.is_camera_selected() {
            self.set_camera_property(id, &value)?
        } else if self.is_physics_selected() {
            self.set_physics_property(id, &value)?
        } else if let Some(index) = self.selected_group() {
            self.set_group_property(index, id, &value)?
        } else if let Some(index) = self.selected_shape() {
            self.set_shape_property(index, id, &value)?
        } else {
            false
        };
        if !handled {
            return Err(format!("unknown 2D scene property '{id}'"));
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn command(&mut self, command: EditorCommand) -> Result<(), String> {
        match command {
            EditorCommand::AddItem | EditorCommand::AddSibling => {
                let id = self.unique_id("shape");
                let shape = Scene2DShape {
                    id: Some(id.clone()),
                    label: Some("New shape".to_string()),
                    ..Scene2DShape::default()
                };
                self.scene_mut().shapes.push(shape);
                self.selection = Selection::single(id);
            }
            EditorCommand::RemoveSelection => {
                let selected_layers = self.selected_layer_ids();
                let selected_shapes: HashSet<String> =
                    self.selected_shape_ids().into_iter().collect();
                let selected_groups: HashSet<String> =
                    self.selected_group_ids().into_iter().collect();
                let selected_camera = self.selection.contains(SCENE_2D_CAMERA_ID);
                let selected_physics = self.selection.contains(SCENE_2D_PHYSICS_ID);
                let mut removed = false;
                for layer in &selected_layers {
                    removed |= layers::remove_selected(&mut self.document.layers, layer);
                }
                if !selected_groups.is_empty() {
                    let before = self.scene().groups.len();
                    self.scene_mut().groups.retain(|group| {
                        !group
                            .id
                            .as_deref()
                            .is_some_and(|id| selected_groups.contains(id))
                    });
                    removed |= self.scene().groups.len() != before;
                }
                if !selected_shapes.is_empty() {
                    let before = self.scene().shapes.len();
                    self.scene_mut().shapes.retain(|shape| {
                        !shape
                            .id
                            .as_deref()
                            .is_some_and(|id| selected_shapes.contains(id))
                    });
                    removed |= self.scene().shapes.len() != before;
                }
                if !selected_groups.is_empty() || !selected_shapes.is_empty() {
                    let stale: HashSet<String> = selected_groups
                        .iter()
                        .chain(selected_shapes.iter())
                        .cloned()
                        .collect();
                    self.scene_mut().parents.retain(|relationship| {
                        !stale.contains(&relationship.child)
                            && !stale.contains(&relationship.parent)
                    });
                }
                if selected_camera && self.scene().camera.is_some() {
                    self.scene_mut().camera = None;
                    removed = true;
                }
                if selected_physics && self.scene().physics.is_some() {
                    self.scene_mut().physics = None;
                    removed = true;
                }
                if !removed {
                    return Err("nothing selected".to_string());
                }
                self.selection = Selection::none();
            }
            EditorCommand::DuplicateSelection => {
                let selected_layers = self.selected_layer_ids();
                let selected_group_ids = self.selected_group_ids();
                let selected_shape_ids = self.selected_shape_ids();
                if selected_layers.is_empty()
                    && selected_group_ids.is_empty()
                    && selected_shape_ids.is_empty()
                {
                    return Err("nothing duplicable selected".to_string());
                }
                let mut duplicates = Vec::new();
                if !selected_layers.is_empty() {
                    let mut original_indices: Vec<usize> = self
                        .document
                        .layers
                        .iter()
                        .enumerate()
                        .filter_map(|(index, layer)| {
                            let selection = layers::layer_selection_id(&layer.id);
                            selected_layers
                                .iter()
                                .any(|id| id == &selection)
                                .then_some(index)
                        })
                        .collect();
                    original_indices.sort_unstable();
                    let originals: Vec<(usize, crate::SceneLayer)> = original_indices
                        .into_iter()
                        .map(|index| (index, self.document.layers[index].clone()))
                        .collect();
                    let mut new_ids = Vec::new();
                    for (original_index, mut copy) in originals.into_iter().rev() {
                        let base = format!("{}_copy", copy.id);
                        let id = layers::unique_layer_id(&self.document.layers, &base);
                        copy.id = id.clone();
                        self.document.layers.insert(original_index + 1, copy);
                        new_ids.push(layers::layer_selection_id(&id));
                    }
                    new_ids.reverse();
                    duplicates.extend(new_ids);
                }
                let mut group_map: std::collections::HashMap<String, String> =
                    std::collections::HashMap::new();
                if !selected_group_ids.is_empty() {
                    let mut original_indices: Vec<usize> = self
                        .scene()
                        .groups
                        .iter()
                        .enumerate()
                        .filter_map(|(index, group)| {
                            let id = group.id.as_deref()?;
                            selected_group_ids
                                .iter()
                                .any(|selected| selected == id)
                                .then_some(index)
                        })
                        .collect();
                    original_indices.sort_unstable();
                    let originals: Vec<(usize, Scene2DGroup, Option<String>)> = original_indices
                        .into_iter()
                        .map(|index| {
                            let group = self.scene().groups[index].clone();
                            let parent = group
                                .id
                                .as_deref()
                                .and_then(|id| self.scene().parent_of(id))
                                .map(str::to_string);
                            (index, group, parent)
                        })
                        .collect();
                    for (original_index, mut copy, _parent) in originals.into_iter().rev() {
                        let old_id = copy.id.clone().unwrap_or_default();
                        let id = self.unique_id("group");
                        copy.id = Some(id.clone());
                        self.scene_mut().groups.insert(original_index + 1, copy);
                        group_map.insert(old_id, id.clone());
                        duplicates.push(id);
                    }
                    // Resolve copies' parent links after all IDs exist so a
                    // selected parent and child map to their duplicated chain.
                    let pending: Vec<(String, Option<String>)> = selected_group_ids
                        .iter()
                        .filter_map(|old| {
                            let new = group_map.get(old)?;
                            let parent = self.scene().parent_of(old).map(|parent| {
                                group_map
                                    .get(parent)
                                    .cloned()
                                    .unwrap_or_else(|| parent.to_string())
                            });
                            Some((new.clone(), parent))
                        })
                        .collect();
                    for (child, parent) in pending {
                        if let Some(parent) = parent {
                            self.scene_mut()
                                .parents
                                .push(Scene2DParent { child, parent });
                        }
                    }
                }
                if !selected_shape_ids.is_empty() {
                    let mut original_indices: Vec<usize> = self
                        .scene()
                        .shapes
                        .iter()
                        .enumerate()
                        .filter_map(|(index, shape)| {
                            let id = shape.id.as_deref()?;
                            selected_shape_ids
                                .iter()
                                .any(|selected| selected == id)
                                .then_some(index)
                        })
                        .collect();
                    original_indices.sort_unstable();
                    let originals: Vec<(usize, Scene2DShape, Option<String>)> = original_indices
                        .into_iter()
                        .map(|index| {
                            let shape = self.scene().shapes[index].clone();
                            let parent = shape
                                .id
                                .as_deref()
                                .and_then(|id| self.scene().parent_of(id))
                                .map(str::to_string);
                            (index, shape, parent)
                        })
                        .collect();
                    let mut new_ids = Vec::new();
                    for (original_index, mut copy, parent) in originals.into_iter().rev() {
                        let id = self.unique_id("shape");
                        copy.id = Some(id.clone());
                        self.scene_mut().shapes.insert(original_index + 1, copy);
                        if let Some(parent) = parent {
                            let parent = group_map.get(&parent).cloned().unwrap_or(parent);
                            self.scene_mut().parents.push(Scene2DParent {
                                child: id.clone(),
                                parent,
                            });
                        }
                        new_ids.push(id);
                    }
                    new_ids.reverse();
                    duplicates.extend(new_ids);
                }
                self.selection = Selection::multiple(duplicates);
            }
            EditorCommand::MoveUp | EditorCommand::MoveDown => {
                let delta = if command == EditorCommand::MoveUp {
                    -1
                } else {
                    1
                };
                let selected_layers = self.selected_layer_ids();
                if !selected_layers.is_empty() {
                    let selected_ids: HashSet<&str> = selected_layers
                        .iter()
                        .filter_map(|selection| layers::parse_layer_selection_id(selection))
                        .collect();
                    move_layers(&mut self.document.layers, &selected_ids, delta);
                }
                let selected_shapes: HashSet<String> =
                    self.selected_shape_ids().into_iter().collect();
                if !selected_shapes.is_empty() {
                    move_shapes(&mut self.scene_mut().shapes, &selected_shapes, delta);
                }
            }
            EditorCommand::ReparentOut => {
                let selected = self.selection.ids().to_vec();
                let mut changed = false;
                for id in selected {
                    let Some(parent) = self.scene().parent_of(&id).map(str::to_string) else {
                        continue;
                    };
                    let grandparent = self.scene().parent_of(&parent).map(str::to_string);
                    self.scene_mut().set_parent(&id, grandparent)?;
                    changed = true;
                }
                if !changed {
                    return Ok(());
                }
            }
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }
}

fn hierarchy_node_exists(scene: &Scene2D, id: &str) -> bool {
    scene
        .groups
        .iter()
        .any(|group| group.id.as_deref() == Some(id))
        || scene
            .shapes
            .iter()
            .any(|shape| shape.id.as_deref() == Some(id))
}

fn set_node_local_transform(
    scene: &mut Scene2D,
    id: &str,
    local: &Scene2DTransform,
) -> Result<(), String> {
    if let Some(group) = scene
        .groups
        .iter_mut()
        .find(|group| group.id.as_deref() == Some(id))
    {
        group.transform = *local;
        return Ok(());
    }
    if let Some(shape) = scene
        .shapes
        .iter_mut()
        .find(|shape| shape.id.as_deref() == Some(id))
    {
        shape.transform = *local;
        return Ok(());
    }
    Err(format!("2D scene node '{id}' does not exist"))
}

fn has_ancestor_in(scene: &Scene2D, id: &str, selected: &HashSet<String>) -> bool {
    let mut current = scene.parent_of(id).map(str::to_string);
    while let Some(parent) = current {
        if selected.contains(&parent) {
            return true;
        }
        current = scene.parent_of(&parent).map(str::to_string);
    }
    false
}

fn hierarchy_depth(scene: &Scene2D, id: &str) -> usize {
    let mut depth = 0;
    let mut current = scene.parent_of(id).map(str::to_string);
    while let Some(parent) = current {
        depth += 1;
        current = scene.parent_of(&parent).map(str::to_string);
        if depth > scene.groups.len() + scene.shapes.len() {
            break;
        }
    }
    depth
}

fn push_hierarchy_node(
    items: &mut Vec<OutlinerItem>,
    scene: &Scene2D,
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
    } else if let Some(shape) = scene.shape(id) {
        let label = shape
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(id);
        format!("[shape] {id} · {label}")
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

fn is_transform_property(id: &str) -> bool {
    matches!(
        id,
        "scene2d.position.x"
            | "scene2d.position.y"
            | "scene2d.rotation"
            | "scene2d.scale.x"
            | "scene2d.scale.y"
    )
}

fn collider_label(collider: &Scene2DCollider) -> &'static str {
    match collider {
        Scene2DCollider::Auto => "Auto",
        Scene2DCollider::Cuboid { .. } => "Cuboid",
        Scene2DCollider::Ball { .. } => "Ball",
        Scene2DCollider::ConvexPolygon { .. } => "ConvexPolygon",
    }
}

fn rectangle_points(size: [f32; 2]) -> Vec<[f32; 2]> {
    let half_x = size[0].abs() * 0.5;
    let half_y = size[1].abs() * 0.5;
    vec![
        [-half_x, -half_y],
        [half_x, -half_y],
        [half_x, half_y],
        [-half_x, half_y],
    ]
}

fn format_convex_points(points: &[[f32; 2]]) -> String {
    points
        .iter()
        .map(|[x, y]| format!("{x},{y}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn parse_convex_points(text: &str) -> Result<Vec<[f32; 2]>, String> {
    let mut points = Vec::new();
    for entry in text.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let mut parts = entry.split(',');
        let x = parts
            .next()
            .ok_or_else(|| "convex points require x,y pairs".to_string())?
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("invalid convex point x in '{entry}'"))?;
        let y = parts
            .next()
            .ok_or_else(|| "convex points require x,y pairs".to_string())?
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("invalid convex point y in '{entry}'"))?;
        if parts.next().is_some() || !x.is_finite() || !y.is_finite() {
            return Err(format!("invalid convex point '{entry}'"));
        }
        points.push([x, y]);
    }
    if points.len() < 3 {
        return Err("convex polygon requires at least 3 points".to_string());
    }
    Ok(points)
}

fn move_shapes(shapes: &mut [Scene2DShape], selected: &HashSet<String>, delta: isize) {
    let is_selected =
        |shape: &Scene2DShape| shape.id.as_deref().is_some_and(|id| selected.contains(id));
    let len = shapes.len();
    if delta < 0 {
        let mut index = 0;
        while index < len {
            if !is_selected(&shapes[index]) {
                index += 1;
                continue;
            }
            let start = index;
            while index + 1 < len && is_selected(&shapes[index + 1]) {
                index += 1;
            }
            let end = index;
            if start > 0 {
                shapes[start - 1..=end].rotate_left(1);
            }
            index = end + 1;
        }
    } else {
        let mut index = len;
        while index > 0 {
            index -= 1;
            if !is_selected(&shapes[index]) {
                continue;
            }
            let end = index;
            while index > 0 && is_selected(&shapes[index - 1]) {
                index -= 1;
            }
            let start = index;
            if end + 1 < len {
                shapes[start..=end + 1].rotate_right(1);
            }
            if index == 0 {
                break;
            }
        }
    }
}

fn move_layers(layers: &mut [crate::SceneLayer], selected: &HashSet<&str>, delta: isize) {
    let is_selected = |layer: &crate::SceneLayer| selected.contains(layer.id.as_str());
    let len = layers.len();
    if delta < 0 {
        let mut index = 0;
        while index < len {
            if !is_selected(&layers[index]) {
                index += 1;
                continue;
            }
            let start = index;
            while index + 1 < len && is_selected(&layers[index + 1]) {
                index += 1;
            }
            let end = index;
            if start > 0 {
                layers[start - 1..=end].rotate_left(1);
            }
            index = end + 1;
        }
    } else {
        let mut index = len;
        while index > 0 {
            index -= 1;
            if !is_selected(&layers[index]) {
                continue;
            }
            let end = index;
            while index > 0 && is_selected(&layers[index - 1]) {
                index -= 1;
            }
            let start = index;
            if end + 1 < len {
                layers[start..=end + 1].rotate_right(1);
            }
            if index == 0 {
                break;
            }
        }
    }
}

fn ensure_ids(scene: &mut Scene2D) {
    let mut ids: HashSet<String> = HashSet::new();
    ids.insert(SCENE_2D_SCENE_ID.to_string());
    ids.insert(SCENE_2D_CAMERA_ID.to_string());
    ids.insert(SCENE_2D_PHYSICS_ID.to_string());
    for index in 0..scene.groups.len() {
        let current = scene.groups[index].id.clone();
        let needs_id = match &current {
            Some(id) if !id.trim().is_empty() && !ids.contains(id) => {
                ids.insert(id.clone());
                false
            }
            _ => true,
        };
        if needs_id {
            let base = format!("group_{index}");
            let id = unique_with(&mut ids, &base);
            scene.groups[index].id = Some(id);
        }
    }
    for index in 0..scene.shapes.len() {
        let current = scene.shapes[index].id.clone();
        let needs_id = match &current {
            Some(id) if !id.trim().is_empty() && !ids.contains(id) => {
                ids.insert(id.clone());
                false
            }
            _ => true,
        };
        if needs_id {
            let base = format!("shape_{index}");
            let id = unique_with(&mut ids, &base);
            scene.shapes[index].id = Some(id);
        }
    }
}

fn unique_with(ids: &mut HashSet<String>, base: &str) -> String {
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

fn text_property(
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

fn number_property(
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

fn bounded_number_property(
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

fn choice_property(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: impl Into<String>,
    options: impl IntoIterator<Item = impl Into<String>>,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Choice(value.into()),
        PropertyKind::choice(options),
    )
}

fn motion_label(motion: Scene2DMotion) -> &'static str {
    match motion {
        Scene2DMotion::Static => "Static",
        Scene2DMotion::Dynamic => "Dynamic",
        Scene2DMotion::Kinematic => "Kinematic",
    }
}
