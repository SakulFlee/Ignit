//! Composition of resolved 3D and 2D scene layers into renderable scenes.
//!
//! Scene layers are additive. Root content keeps its stable IDs and authored
//! settings (camera, environment, physics, background); nested matching-kind
//! content receives a layer-scoped ID namespace and is recorded in a source map
//! so the editor can select the owning layer row and open the child document.

use std::collections::HashMap;

use ignit_2d::document::{Scene2D, Scene2DGroup, Scene2DShape};
use ignit_procgeo::scene::{SceneBuilder, SceneGroup, SceneParent};

use crate::document::SceneKind;
use crate::layers;
use crate::loader::ResolvedScene;

/// One composed nested layer object and the layer row/document that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedSource {
    /// Selection ID of the owning top-level layer row.
    pub layer_selection_id: String,
    /// Asset-root logical path of the owning layer document.
    pub path: String,
}

/// Flattened content of a resolved scene document tree.
#[derive(Clone, Debug, Default)]
pub struct ComposedScene {
    /// Root kind of the document.
    pub kind: Option<SceneKind>,
    /// Composed 3D scene for a 3D root, or empty for other roots.
    pub scene_3d: Option<SceneBuilder>,
    /// Composed 2D scene for a 2D root, or empty for other roots.
    pub scene_2d: Option<Scene2D>,
    /// Mapping from composed nested object IDs to their owning layer.
    pub sources: HashMap<String, ComposedSource>,
    /// Non-fatal layer composition diagnostics (for example mixed kinds).
    pub diagnostics: Vec<String>,
}

impl ComposedScene {
    /// Returns the owning layer for a composed nested object ID, if any.
    pub fn source_for(&self, id: &str) -> Option<&ComposedSource> {
        self.sources.get(id)
    }

    /// Returns diagnostics as one user-facing line.
    pub fn diagnostics_text(&self) -> String {
        self.diagnostics.join("; ")
    }
}

/// Composes visible matching-kind 3D/2D layers under a resolved root scene.
///
/// UI layers are left to the UI layer spawner. Nested cameras, environments,
/// physics settings, and backgrounds are ignored so the root document owns
/// those settings.
pub fn compose_resolved_scene(resolved: &ResolvedScene) -> ComposedScene {
    let kind = resolved.document.kind();
    let mut composed = ComposedScene {
        kind: Some(kind),
        scene_3d: match kind {
            SceneKind::Scene3D => resolved.document.as_scene_3d().cloned(),
            _ => None,
        },
        scene_2d: match kind {
            SceneKind::Scene2D => resolved.document.as_scene_2d().cloned(),
            _ => None,
        },
        ..ComposedScene::default()
    };
    let mut layout_state = LayoutState {
        kind,
        composed: &mut composed,
    };
    visit(resolved, "", None, true, &mut layout_state);
    composed
}

struct LayoutState<'a> {
    kind: SceneKind,
    composed: &'a mut ComposedScene,
}

fn visit(
    resolved: &ResolvedScene,
    namespace: &str,
    top_layer: Option<(&str, &str)>,
    visible_parent: bool,
    state: &mut LayoutState<'_>,
) {
    for layer in &resolved.layers {
        let visible = visible_parent && layer.layer.visible;
        if !visible {
            continue;
        }
        let child_kind = layer.scene.document.kind();
        if child_kind == SceneKind::Ui {
            continue;
        }
        let owner = top_layer.unwrap_or((&layer.layer.id, &layer.layer.path));
        let owner_selection = layers::layer_selection_id(owner.0);
        if child_kind != state.kind {
            state.composed.diagnostics.push(format!(
                "layer '{}' ({}) is a {} scene and cannot be composited into a {} scene",
                layer.layer.id,
                layer.layer.path,
                kind_label(child_kind),
                kind_label(state.kind),
            ));
            continue;
        }
        let child_namespace = format!("{namespace}{}::", layer.layer.id);
        match child_kind {
            SceneKind::Scene3D => merge_3d(
                &layer.scene.document,
                &child_namespace,
                &owner_selection,
                owner.1,
                state,
            ),
            SceneKind::Scene2D => merge_2d(
                &layer.scene.document,
                &child_namespace,
                &owner_selection,
                owner.1,
                state,
            ),
            SceneKind::Ui => unreachable!(),
        }
        visit(&layer.scene, &child_namespace, Some(owner), visible, state);
    }
}

fn kind_label(kind: SceneKind) -> &'static str {
    match kind {
        SceneKind::Scene3D => "3D",
        SceneKind::Scene2D => "2D",
        SceneKind::Ui => "UI",
    }
}

fn scoped_id(namespace: &str, id: Option<&str>, fallback: &str) -> String {
    let base = id.filter(|id| !id.trim().is_empty()).unwrap_or(fallback);
    format!("{namespace}{base}")
}

fn record(
    sources: &mut HashMap<String, ComposedSource>,
    id: &str,
    owner_selection: &str,
    owner_path: &str,
) {
    sources.insert(
        id.to_string(),
        ComposedSource {
            layer_selection_id: owner_selection.to_string(),
            path: owner_path.to_string(),
        },
    );
}

fn merge_3d(
    document: &crate::document::SceneDocument,
    namespace: &str,
    owner_selection: &str,
    owner_path: &str,
    state: &mut LayoutState<'_>,
) {
    let Some(source) = document.as_scene_3d() else {
        return;
    };
    let ComposedScene {
        scene_3d, sources, ..
    } = &mut *state.composed;
    let Some(target) = scene_3d.as_mut() else {
        return;
    };
    let mut material_names = HashMap::new();
    for (name, material) in &source.materials {
        let scoped = format!("{namespace}{name}");
        material_names.insert(name.clone(), scoped.clone());
        target
            .materials
            .entry(scoped)
            .or_insert_with(|| material.clone());
    }
    for (index, entity) in source.entities.iter().enumerate() {
        let mut entity = entity.clone();
        let id = scoped_id(namespace, entity.id.as_deref(), &format!("entity_{index}"));
        entity.id = Some(id.clone());
        if let Some(material) = material_names.get(&entity.material) {
            entity.material = material.clone();
        }
        record(sources, &id, owner_selection, owner_path);
        target.entities.push(entity);
    }
    for (index, group) in source.groups.iter().enumerate() {
        let mut group: SceneGroup = group.clone();
        let id = scoped_id(namespace, group.id.as_deref(), &format!("group_{index}"));
        group.id = Some(id.clone());
        record(sources, &id, owner_selection, owner_path);
        target.groups.push(group);
    }
    for (index, model) in source.models.iter().enumerate() {
        let mut model = model.clone();
        let id = scoped_id(namespace, model.id.as_deref(), &format!("model_{index}"));
        model.id = Some(id.clone());
        record(sources, &id, owner_selection, owner_path);
        target.models.push(model);
    }
    for (index, light) in source.lights.iter().enumerate() {
        let mut light = light.clone();
        let id = scoped_id(namespace, light.id.as_deref(), &format!("light_{index}"));
        light.id = Some(id.clone());
        record(sources, &id, owner_selection, owner_path);
        target.lights.push(light);
    }
    for (index, source_audio) in source.audio_sources.iter().enumerate() {
        let mut audio = source_audio.clone();
        let id = scoped_id(
            namespace,
            audio.id.as_deref(),
            &format!("audio_source_{index}"),
        );
        audio.id = Some(id.clone());
        record(sources, &id, owner_selection, owner_path);
        target.audio_sources.push(audio);
    }
    for (index, zone) in source.audio_zones.iter().enumerate() {
        let mut zone = zone.clone();
        let id = scoped_id(
            namespace,
            zone.id.as_deref(),
            &format!("audio_zone_{index}"),
        );
        zone.id = Some(id.clone());
        record(sources, &id, owner_selection, owner_path);
        target.audio_zones.push(zone);
    }
    for parent in &source.parents {
        target.parents.push(SceneParent {
            child: format!("{namespace}{}", parent.child),
            parent: format!("{namespace}{}", parent.parent),
        });
    }
}

fn merge_2d(
    document: &crate::document::SceneDocument,
    namespace: &str,
    owner_selection: &str,
    owner_path: &str,
    state: &mut LayoutState<'_>,
) {
    let Some(source) = document.as_scene_2d() else {
        return;
    };
    let ComposedScene {
        scene_2d, sources, ..
    } = &mut *state.composed;
    let Some(target) = scene_2d.as_mut() else {
        return;
    };
    let mut shape_ids = HashMap::new();
    let mut group_ids = HashMap::new();
    for (index, shape) in source.shapes.iter().enumerate() {
        let mapped = scoped_id(namespace, shape.id.as_deref(), &format!("shape_{index}"));
        if let Some(original) = &shape.id {
            shape_ids.insert(original.clone(), mapped.clone());
        }
        let mut copy: Scene2DShape = shape.clone();
        copy.id = Some(mapped.clone());
        record(sources, &mapped, owner_selection, owner_path);
        target.shapes.push(copy);
    }
    for (index, group) in source.groups.iter().enumerate() {
        let mapped = scoped_id(namespace, group.id.as_deref(), &format!("group_{index}"));
        if let Some(original) = &group.id {
            group_ids.insert(original.clone(), mapped.clone());
        }
        let mut copy: Scene2DGroup = group.clone();
        copy.id = Some(mapped.clone());
        record(sources, &mapped, owner_selection, owner_path);
        target.groups.push(copy);
    }
    for parent in &source.parents {
        target.parents.push(ignit_2d::Scene2DParent {
            child: shape_ids
                .get(&parent.child)
                .cloned()
                .or_else(|| group_ids.get(&parent.child).cloned())
                .unwrap_or_else(|| format!("{namespace}{}", parent.child)),
            parent: group_ids
                .get(&parent.parent)
                .cloned()
                .unwrap_or_else(|| format!("{namespace}{}", parent.parent)),
        });
    }
}
