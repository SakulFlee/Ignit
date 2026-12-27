//! Spawning and fitting UI layers resolved from a scene document.
//!
//! Nested UI scene layers use the same resolver as the data model and spawn
//! through [`ignit_ui::spawn_document_with_prefix`], so their stable node IDs
//! are namespaced and cannot collide with the host UI forest. The helpers here
//! are shared by the unified editor preview and runtime game loaders.

use ignit_ecs::{Entity, World};
use ignit_ui::{UiDocument, UiRect, UiView};

use crate::document::{SceneKind, SceneLayer};
use crate::loader::ResolvedScene;

/// One spawned UI layer and the geometry needed to refit it on resize.
#[derive(Clone, Debug)]
pub struct SpawnedUiLayer {
    /// Layer declaration from the parent scene.
    pub layer: SceneLayer,
    /// Resolved scene path that supplied the UI document.
    pub path: String,
    /// Reference viewport size from the UI document.
    pub reference_size: ignit_ui::UiSize,
    /// Spawned root entities belonging to this layer.
    pub roots: Vec<Entity>,
}

/// Collects visible UI layers in declaration order, recursively inspecting
/// nested scene layers.
pub fn collect_visible_ui_layers(resolved: &ResolvedScene) -> Vec<(&SceneLayer, &UiDocument)> {
    fn visit<'a>(
        resolved: &'a ResolvedScene,
        visible_parent: bool,
        out: &mut Vec<(&'a SceneLayer, &'a UiDocument)>,
    ) {
        for layer in &resolved.layers {
            let visible = visible_parent && layer.layer.visible;
            if !visible {
                continue;
            }
            if let Some(document) = layer.scene.document.as_ui() {
                out.push((&layer.layer, document));
            }
            visit(&layer.scene, visible, out);
        }
    }
    let mut out = Vec::new();
    visit(resolved, true, &mut out);
    out
}

/// Spawns every visible UI layer of `resolved` under `document_name` with
/// namespaced node IDs and fitted views.
///
/// On failure, any roots spawned earlier in the call are removed through
/// [`ignit_ui::despawn_document`].
pub fn spawn_resolved_ui_layers(
    world: &mut World,
    resolved: &ResolvedScene,
    document_name: &str,
    id_prefix: &str,
    viewport: UiRect,
    base_order: i32,
) -> Result<Vec<SpawnedUiLayer>, String> {
    let layers = collect_visible_ui_layers(resolved);
    let mut spawned = Vec::with_capacity(layers.len());
    for (index, (layer, document)) in layers.into_iter().enumerate() {
        let namespace = format!("{id_prefix}{index}__");
        let roots = match ignit_ui::spawn_document_with_prefix(
            world,
            document,
            Some(document_name),
            &namespace,
        ) {
            Ok(roots) => roots,
            Err(error) => {
                ignit_ui::despawn_document(world, document_name);
                return Err(format!("UI layer '{}': {error}", layer.id));
            }
        };
        let reference_size = document.reference_size();
        let view = UiView::fit_in(
            viewport,
            reference_size,
            base_order.saturating_add(index as i32),
        );
        for root in &roots {
            if let Some(store) = world.get_component_store_mut::<UiView>()
                && let Some(current) = store.get_mut_store().get_component_mut(root.index)
            {
                *current = view;
            }
        }
        spawned.push(SpawnedUiLayer {
            layer: layer.clone(),
            path: layer.path.clone(),
            reference_size,
            roots,
        });
    }
    Ok(spawned)
}

/// Refits previously spawned UI layers into `viewport`.
pub fn apply_ui_layer_views(
    world: &mut World,
    layers: &[SpawnedUiLayer],
    viewport: Option<UiRect>,
    base_order: i32,
) {
    for (index, layer) in layers.iter().enumerate() {
        let view = viewport.map(|viewport| {
            UiView::fit_in(
                viewport,
                layer.reference_size,
                base_order.saturating_add(index as i32),
            )
        });
        for root in &layer.roots {
            if let Some(store) = world.get_component_store_mut::<UiView>()
                && let Some(current) = store.get_mut_store().get_component_mut(root.index)
            {
                if let Some(view) = view {
                    *current = view;
                } else {
                    current.visible = false;
                }
            }
        }
    }
}

/// Spawns UI layers from a root document resolved through `FileManager`.
///
/// Runtime games can call this after loading their root scene through the
/// unified scene document loader; the phase is invisible when the scene has no
/// UI layers.
pub fn spawn_scene_ui_layers(
    world: &mut World,
    root_path: &str,
    document_name: &str,
    id_prefix: &str,
    viewport: UiRect,
    base_order: i32,
) -> Result<Vec<SpawnedUiLayer>, String> {
    let resolved = crate::resolve_scene_document_from_file_manager(root_path)
        .map_err(|error| error.to_string())?;
    spawn_resolved_ui_layers(
        world,
        &resolved,
        document_name,
        id_prefix,
        viewport,
        base_order,
    )
}

/// Returns true when `resolved` contains at least one visible UI layer.
pub fn has_visible_ui_layers(resolved: &ResolvedScene) -> bool {
    !collect_visible_ui_layers(resolved).is_empty()
}

/// Scene kinds whose layers can contain UI overlays.
pub fn supports_ui_layers(kind: SceneKind) -> bool {
    matches!(kind, SceneKind::Scene3D | SceneKind::Scene2D)
}
