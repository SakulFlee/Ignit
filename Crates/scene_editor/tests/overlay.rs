//! Editor save tests for sparse scene overlays.

use ignit_editor::EditorDocument;
use ignit_procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
};
use ignit_scene_document::{SceneDocument, SceneKind, SceneOverlay, SceneOverlayContent};
use ignit_scene_editor::SceneEditorDocument;

fn entity(id: &str, x: f32) -> EntityDescriptor {
    EntityDescriptor {
        id: Some(id.to_string()),
        label: None,
        shape: SceneShape::Box {
            size: [1.0, 1.0, 1.0],
        },
        material: "mat".to_string(),
        transform: TransformDef {
            position: [x, 0.0, 0.0],
            ..TransformDef::default()
        },
        material_override: None,
        physics: None,
    }
}

fn base() -> SceneDocument {
    let mut scene = SceneBuilder::new();
    scene.materials.insert(
        "mat".to_string(),
        SceneMaterial::Color {
            albedo: [1.0, 0.0, 0.0, 1.0],
            metallic: 0.0,
            roughness: 1.0,
        },
    );
    scene.entities.push(entity("a", 0.0));
    scene.entities.push(entity("b", 2.0));
    SceneDocument::scene_3d(scene)
}

#[test]
fn editor_save_writes_only_changed_records() {
    let base = base();
    let mut effective_scene = base.as_scene_3d().unwrap().clone();
    effective_scene.entities[0] = entity("a", 9.0);
    effective_scene.entities.pop();
    effective_scene.entities.push(entity("c", 4.0));
    let effective = SceneDocument::scene_3d(effective_scene.clone());

    let mut editor = SceneEditorDocument::from_overlay(base.clone(), effective).unwrap();
    let path = std::env::temp_dir().join(format!("ignit-overlay-save-{}.ron", std::process::id()));
    editor.save_to(&path.to_string_lossy()).unwrap();

    let overlay = SceneOverlay::load(&path).unwrap();
    let SceneOverlayContent::Scene3D(content) = &overlay.content else {
        panic!("expected 3D overlay");
    };
    assert_eq!(content.override_entities.len(), 1);
    assert_eq!(content.override_entities[0].id.as_deref(), Some("a"));
    assert_eq!(content.remove_entities, vec!["b".to_string()]);
    assert_eq!(content.add_entities.len(), 1);
    assert_eq!(content.add_entities[0].id.as_deref(), Some("c"));
    assert!(content.override_materials.is_empty());

    let applied = overlay.apply(&base).unwrap();
    let applied_scene = applied.document.as_scene_3d().unwrap();
    assert_eq!(applied_scene.entities, effective_scene.entities);
    let _ = std::fs::remove_file(path);
}

#[test]
fn unchanged_overlay_saves_empty_delta() {
    let base = base();
    let mut editor = SceneEditorDocument::from_overlay(base.clone(), base.clone()).unwrap();
    let path = std::env::temp_dir().join(format!("ignit-overlay-empty-{}.ron", std::process::id()));
    editor.save_to(&path.to_string_lossy()).unwrap();
    let overlay = SceneOverlay::load(&path).unwrap();
    assert_eq!(overlay.kind, SceneKind::Scene3D);
    assert!(overlay.is_empty());
    let _ = std::fs::remove_file(path);
}
