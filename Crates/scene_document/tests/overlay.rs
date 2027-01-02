//! Scene overlay merge, diff, and runtime-source tests.

use ignit_2d::Scene2DShape;
use ignit_procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneCamera, SceneMaterial, SceneShape, TransformDef,
};
use ignit_scene_document::{
    SceneDocument, SceneKind, SceneOverlay, SceneOverlayContent, SceneOverlaySource,
};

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

fn base_3d() -> SceneDocument {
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
    scene.camera = Some(SceneCamera::default());
    SceneDocument::scene_3d(scene)
}

#[test]
fn three_d_overlay_round_trips_changes() {
    let base = base_3d();
    let mut effective = base.as_scene_3d().unwrap().clone();
    effective.entities[0] = entity("a", 5.0);
    effective.entities.pop();
    effective.entities.push(entity("c", 7.0));
    effective.camera = None;
    let effective = SceneDocument::scene_3d(effective);

    let overlay = SceneOverlay::diff(&base, &effective).unwrap();
    assert_eq!(overlay.kind, SceneKind::Scene3D);
    assert_eq!(
        overlay.apply(&base).unwrap().document.kind(),
        SceneKind::Scene3D
    );

    let applied = overlay.apply(&base).unwrap();
    let applied_scene = applied.document.as_scene_3d().unwrap();
    let expected = effective.as_scene_3d().unwrap();
    assert_eq!(applied_scene.entities, expected.entities);
    assert_eq!(applied_scene.camera, expected.camera);
    assert!(applied.diagnostics.is_empty(), "{:?}", applied.diagnostics);
}

#[test]
fn stale_override_does_not_resurrect_base_item() {
    let base = base_3d();
    let mut overlay = SceneOverlay::empty(SceneKind::Scene3D);
    if let SceneOverlayContent::Scene3D(content) = &mut overlay.content {
        content
            .override_entities
            .push(entity("removed-in-code", 1.0));
    }
    let applied = overlay.apply(&base).unwrap();
    let scene = applied.document.as_scene_3d().unwrap();
    assert!(
        scene
            .entities
            .iter()
            .all(|entity| entity.id.as_deref() != Some("removed-in-code"))
    );
    assert!(
        applied
            .diagnostics
            .iter()
            .any(|line| line.contains("stale entity override"))
    );
}

#[test]
fn two_d_overlay_round_trips_changes() {
    let base = SceneDocument::scene_2d(ignit_2d::Scene2D {
        shapes: vec![
            Scene2DShape {
                id: Some("one".to_string()),
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("two".to_string()),
                ..Scene2DShape::default()
            },
        ],
        camera: Some(Default::default()),
        ..Default::default()
    });
    let mut effective_scene = base.as_scene_2d().unwrap().clone();
    effective_scene.shapes[0].color = [0.0, 1.0, 0.0, 1.0];
    effective_scene.shapes.remove(1);
    effective_scene.shapes.push(Scene2DShape {
        id: Some("three".to_string()),
        ..Scene2DShape::default()
    });
    effective_scene.camera = None;
    let effective = SceneDocument::scene_2d(effective_scene);

    let overlay = SceneOverlay::diff(&base, &effective).unwrap();
    let applied = overlay.apply(&base).unwrap();
    let applied_scene = applied.document.as_scene_2d().unwrap();
    let expected = effective.as_scene_2d().unwrap();
    assert_eq!(applied_scene.shapes, expected.shapes);
    assert_eq!(applied_scene.camera, expected.camera);
}

#[test]
fn source_resolves_missing_overlay_to_base() {
    let base = base_3d();
    let source = SceneOverlaySource::new(base.clone(), "Scenes/definitely-missing-overlay.ron");
    let resolved = source.resolve().unwrap();
    assert_eq!(resolved.document.kind(), SceneKind::Scene3D);
    assert!(resolved.document.as_scene_3d().unwrap().entities.len() == 2);
}

#[test]
fn two_d_editor_saves_sparse_overlay() {
    use ignit_scene_document::Scene2DEditorDocument;

    let base = SceneDocument::scene_2d(ignit_2d::Scene2D {
        shapes: vec![
            Scene2DShape {
                id: Some("one".to_string()),
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("two".to_string()),
                ..Scene2DShape::default()
            },
        ],
        ..Default::default()
    });
    let mut effective_scene = base.as_scene_2d().unwrap().clone();
    effective_scene.shapes[0].color = [0.0, 0.0, 1.0, 1.0];
    effective_scene.shapes.remove(1);
    let effective = SceneDocument::scene_2d(effective_scene.clone());

    let mut editor = Scene2DEditorDocument::from_overlay(base.clone(), effective).unwrap();
    let path =
        std::env::temp_dir().join(format!("ignit-2d-overlay-save-{}.ron", std::process::id()));
    ignit_editor::EditorDocument::save_to(&mut editor, &path.to_string_lossy()).unwrap();
    let overlay = SceneOverlay::load(&path).unwrap();
    let SceneOverlayContent::Scene2D(content) = &overlay.content else {
        panic!("expected 2D overlay");
    };
    assert_eq!(content.override_shapes.len(), 1);
    assert_eq!(content.add_shapes.len(), 0);
    assert_eq!(content.remove_shapes, vec!["two".to_string()]);
    let applied = overlay.apply(&base).unwrap();
    assert_eq!(
        applied.document.as_scene_2d().unwrap().shapes,
        effective_scene.shapes
    );
    let _ = std::fs::remove_file(path);
}
