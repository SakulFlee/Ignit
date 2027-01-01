//! Composed scene layer tests.

use ignit_2d::document::{Scene2D, Scene2DShape, Scene2DTransform};
use ignit_procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneCamera, SceneEnvironment, SceneMaterial, SceneShape,
};
use ignit_scene_document::{
    MemorySceneSource, SceneDocument, SceneLayer, compose_resolved_scene, resolve_scene_document,
};

fn cube_scene(id: &str, material: &str) -> SceneBuilder {
    let mut scene = SceneBuilder::new();
    scene.materials.insert(
        material.to_string(),
        SceneMaterial::Color {
            albedo: [1.0; 4],
            metallic: 0.0,
            roughness: 0.5,
        },
    );
    scene.entities.push(EntityDescriptor {
        physics: None,
        id: Some(id.to_string()),
        label: None,
        shape: SceneShape::Box {
            size: [1.0, 1.0, 1.0],
        },
        material: material.to_string(),
        transform: Default::default(),
        material_override: None,
    });
    scene
}

#[test]
fn composes_visible_3d_layers_with_scoped_ids_and_source_map() {
    let incompatible = SceneDocument::scene_2d(Scene2D::default());
    let root_scene = SceneDocument::scene_3d(cube_scene("root", "m"))
        .with_layer(SceneLayer::new("child", "Scenes/child.ron"))
        .with_layer(SceneLayer::new("hidden", "Scenes/hidden.ron").with_visible(false))
        .with_layer(SceneLayer::new("mixed", "Scenes/mixed.ron"));
    let resolved =
        resolve_scene_document("Scenes/root.ron", &make_source(&root_scene, &incompatible))
            .expect("resolve");
    let composed = compose_resolved_scene(&resolved);
    let scene = composed.scene_3d.as_ref().expect("3D scene");
    let ids: Vec<&str> = scene
        .entities
        .iter()
        .map(|entity| entity.id.as_deref().unwrap())
        .collect();
    assert!(ids.contains(&"root"));
    assert!(ids.contains(&"child::crate"));
    assert!(ids.contains(&"child::nested::nested"));
    assert!(!ids.iter().any(|id| id.contains("hidden")));
    assert!(scene.materials.contains_key("child::m"));
    assert!(scene.materials.contains_key("child::nested::m"));
    let child_entity = scene
        .entities
        .iter()
        .find(|entity| entity.id.as_deref() == Some("child::crate"))
        .unwrap();
    assert_eq!(child_entity.material, "child::m");
    assert!(scene.camera.is_none());
    assert!(scene.environment.is_none());
    let source = composed.source_for("child::crate").unwrap();
    assert_eq!(source.layer_selection_id, "__scene_layer:child");
    assert_eq!(source.path, "Scenes/child.ron");
    assert_eq!(
        composed
            .source_for("child::nested::nested")
            .unwrap()
            .layer_selection_id,
        "__scene_layer:child"
    );
    assert!(composed.source_for("root").is_none());
    assert!(composed.diagnostics_text().contains("cannot be composited"));
}

fn make_source(root: &SceneDocument, mixed: &SceneDocument) -> MemorySceneSource {
    let child = SceneDocument::scene_3d({
        let mut c = cube_scene("crate", "m");
        c.camera = Some(SceneCamera::default());
        c.environment = Some(SceneEnvironment::default());
        c
    })
    .with_layer(SceneLayer::new("nested", "Scenes/nested.ron"));
    MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", root)
        .unwrap()
        .insert_scene("Scenes/child.ron", &child)
        .unwrap()
        .insert_scene(
            "Scenes/nested.ron",
            &SceneDocument::scene_3d(cube_scene("nested", "m")),
        )
        .unwrap()
        .insert_scene(
            "Scenes/hidden.ron",
            &SceneDocument::scene_3d(cube_scene("hidden", "m")),
        )
        .unwrap()
        .insert_scene("Scenes/mixed.ron", mixed)
        .unwrap()
}

#[test]
fn composes_2d_layers_preserving_order_parent_links_and_root_settings() {
    let mut child = Scene2D::default();
    child.groups.push(ignit_2d::Scene2DGroup {
        id: Some("group".into()),
        transform: Scene2DTransform::from_translation([4.0, 0.0]),
        ..ignit_2d::Scene2DGroup::default()
    });
    child.shapes.push(Scene2DShape {
        id: Some("b".into()),
        transform: Scene2DTransform::from_translation([1.0, 0.0]),
        ..Scene2DShape::default()
    });
    child.set_parent("b", Some("group")).unwrap();
    child.camera = Some(ignit_2d::Scene2DCamera::orthographic(10.0));
    child.background = Some([1.0, 0.0, 0.0, 1.0]);

    let mut root = Scene2D::default();
    root.shapes.push(Scene2DShape {
        id: Some("root".into()),
        ..Scene2DShape::default()
    });
    root.background = Some([0.0, 0.0, 1.0, 1.0]);
    root.camera = Some(ignit_2d::Scene2DCamera::orthographic(64.0));

    let root_doc =
        SceneDocument::scene_2d(root).with_layer(SceneLayer::new("props", "Scenes/props.ron"));
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &root_doc)
        .unwrap()
        .insert_scene("Scenes/props.ron", &SceneDocument::scene_2d(child))
        .unwrap();
    let resolved = resolve_scene_document("Scenes/root.ron", &source).unwrap();
    let composed = compose_resolved_scene(&resolved);
    let scene = composed.scene_2d.as_ref().unwrap();
    let ids: Vec<&str> = scene
        .shapes
        .iter()
        .map(|shape| shape.id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, vec!["root", "props::b"]);
    assert_eq!(scene.parent_of("props::b"), Some("props::group"));
    assert_eq!(scene.parent_of("props::b"), Some("props::group"));
    assert_eq!(scene.background, Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(
        scene.camera,
        Some(ignit_2d::Scene2DCamera::orthographic(64.0))
    );
    assert_eq!(
        scene
            .shape_world_transform(scene.shape("props::b").unwrap())
            .position,
        [5.0, 0.0]
    );
    assert_eq!(
        composed.source_for("props::b").unwrap().layer_selection_id,
        "__scene_layer:props"
    );
}
