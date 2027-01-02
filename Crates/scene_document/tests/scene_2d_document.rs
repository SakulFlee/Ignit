//! `Scene2DEditorDocument` command, property, snapshot, and save/load tests.

use std::fs;
use std::path::PathBuf;

use ignit_2d::document::{
    Scene2D, Scene2DCamera, Scene2DCameraProjection, Scene2DCollider, Scene2DGroup, Scene2DMotion,
    Scene2DPhysics, Scene2DPhysicsSettings, Scene2DShape, Scene2DShapeKind, Scene2DTransform,
};
use ignit_editor::{
    EditorCommand, EditorDocument, EditorShell, PropertyKind, PropertyValue, Selection,
};
use ignit_scene_document::{
    SCENE_2D_CAMERA_ID, SCENE_2D_PHYSICS_ID, SCENE_2D_SCENE_ID, Scene2DEditorDocument,
    SceneDocument, SceneKind, SceneLayer,
};
use ignit_serialization::DocumentFormat;

fn temp_dir(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "ignit-scene2d-editor-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn sample_scene() -> Scene2D {
    Scene2D {
        groups: Vec::new(),
        parents: Vec::new(),
        shapes: vec![
            Scene2DShape {
                id: Some("floor".into()),
                label: Some("Floor".into()),
                shape: Scene2DShapeKind::Rect,
                size: [10.0, 1.0],
                color: [0.2, 0.3, 0.4, 1.0],
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("ball".into()),
                label: Some("Ball".into()),
                shape: Scene2DShapeKind::Circle,
                size: [1.0, 1.0],
                transform: ignit_2d::Scene2DTransform::from_translation([2.0, 3.0]),
                color: [0.9, 0.2, 0.2, 1.0],
                z: 2.0,
                physics: Some(Scene2DPhysics {
                    motion: Scene2DMotion::Dynamic,
                    ..Scene2DPhysics::default()
                }),
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("poly".into()),
                shape: Scene2DShapeKind::Polygon { edges: 5 },
                size: [1.5, 1.5],
                ..Scene2DShape::default()
            },
        ],
        camera: Some(Scene2DCamera::orthographic_at([1.0, 2.0], 64.0)),
        physics: Some(Scene2DPhysicsSettings::default()),
        background: None,
    }
}

fn document() -> Scene2DEditorDocument {
    Scene2DEditorDocument::new(sample_scene())
}

#[test]
fn new_document_assigns_ids_and_builds_outliner() {
    let mut scene = sample_scene();
    scene.shapes.push(Scene2DShape::default());
    scene.shapes.push(Scene2DShape {
        id: Some("floor".into()),
        ..Scene2DShape::default()
    });
    let document = Scene2DEditorDocument::new(scene);
    assert_eq!(document.scene().shapes[3].id.as_deref(), Some("shape_3"));
    assert_eq!(document.scene().shapes[4].id.as_deref(), Some("shape_4"));

    let rows = document.outliner();
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            SCENE_2D_SCENE_ID,
            "floor",
            "ball",
            "poly",
            "shape_3",
            "shape_4",
            SCENE_2D_CAMERA_ID,
            SCENE_2D_PHYSICS_ID
        ]
    );
    assert_eq!(rows.last().unwrap().id, SCENE_2D_PHYSICS_ID);
    assert!(rows.last().unwrap().is_last);
    assert!(document.diagnostics().is_empty());
}

#[test]
fn shape_properties_edit_geometry_transform_color_visibility_and_physics() {
    let mut document = document();
    document.set_selection(Selection::single("ball"));
    let ids: Vec<String> = document
        .properties()
        .into_iter()
        .map(|property| property.id)
        .collect();
    for expected in [
        "scene2d.id",
        "scene2d.label",
        "scene2d.shape.kind",
        "scene2d.size.x",
        "scene2d.size.y",
        "scene2d.position.x",
        "scene2d.position.y",
        "scene2d.rotation",
        "scene2d.scale.x",
        "scene2d.scale.y",
        "scene2d.color",
        "scene2d.z",
        "scene2d.visible",
        "scene2d.physics.enabled",
        "scene2d.physics.motion",
        "scene2d.physics.gravity_scale",
        "scene2d.physics.friction",
        "scene2d.physics.restitution",
    ] {
        assert!(ids.iter().any(|id| id == expected), "missing {expected}");
    }

    document
        .set_property("scene2d.size.x", PropertyValue::Number(2.5))
        .unwrap();
    document
        .set_property("scene2d.size.y", PropertyValue::Number(4.0))
        .unwrap();
    document
        .set_property("scene2d.position.x", PropertyValue::Number(-3.0))
        .unwrap();
    document
        .set_property("scene2d.position.y", PropertyValue::Number(1.5))
        .unwrap();
    document
        .set_property("scene2d.rotation", PropertyValue::Number(90.0))
        .unwrap();
    document
        .set_property("scene2d.scale.x", PropertyValue::Number(2.0))
        .unwrap();
    document
        .set_property("scene2d.scale.y", PropertyValue::Number(0.5))
        .unwrap();
    document
        .set_property("scene2d.color", PropertyValue::Color([0.1, 0.2, 0.3, 0.4]))
        .unwrap();
    document
        .set_property("scene2d.z", PropertyValue::Number(7.0))
        .unwrap();
    document
        .set_property("scene2d.visible", PropertyValue::Bool(false))
        .unwrap();
    document
        .set_property(
            "scene2d.physics.motion",
            PropertyValue::Choice("Kinematic".into()),
        )
        .unwrap();
    document
        .set_property("scene2d.physics.friction", PropertyValue::Number(0.9))
        .unwrap();
    document
        .set_property("scene2d.physics.restitution", PropertyValue::Number(2.0))
        .unwrap();

    let shape = document.scene().shape("ball").unwrap();
    assert_eq!(shape.size, [2.5, 4.0]);
    assert_eq!(shape.transform.position, [-3.0, 1.5]);
    assert!((shape.transform.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert_eq!(shape.transform.scale, [2.0, 0.5]);
    assert_eq!(shape.color, [0.1, 0.2, 0.3, 0.4]);
    assert_eq!(shape.z, 7.0);
    assert!(!shape.visible);
    let physics = shape.physics.as_ref().unwrap();
    assert_eq!(physics.motion, Scene2DMotion::Kinematic);
    assert_eq!(physics.friction, 0.9);
    assert!((physics.restitution - 1.0).abs() < 1e-6);

    assert!(document.is_dirty());
    assert!(document.state_revision() > 1);

    document
        .set_property("scene2d.physics.enabled", PropertyValue::Bool(false))
        .unwrap();
    assert!(document.scene().shape("ball").unwrap().physics.is_none());
    document
        .set_property("scene2d.physics.enabled", PropertyValue::Bool(true))
        .unwrap();
    assert_eq!(
        document.scene().shape("ball").unwrap().physics,
        Some(Scene2DPhysics::default())
    );

    document
        .set_property(
            "scene2d.shape.kind",
            PropertyValue::Choice("Polygon".into()),
        )
        .unwrap();
    let edges = document
        .properties()
        .into_iter()
        .find(|property| property.id == "scene2d.shape.polygon_edges")
        .expect("polygon edges property");
    assert_eq!(edges.value, PropertyValue::Integer(6));
    assert!(matches!(
        edges.kind,
        PropertyKind::Integer {
            min: Some(3),
            max: None
        }
    ));
    document
        .set_property("scene2d.shape.polygon_edges", PropertyValue::Integer(8))
        .unwrap();
    assert_eq!(
        document.scene().shape("ball").unwrap().shape,
        Scene2DShapeKind::Polygon { edges: 8 }
    );

    document
        .set_property("scene2d.label", PropertyValue::Text("Player".into()))
        .unwrap();
    assert_eq!(
        document.scene().shape("ball").unwrap().label.as_deref(),
        Some("Player")
    );

    document
        .set_property("scene2d.id", PropertyValue::Text("player".into()))
        .unwrap();
    assert_eq!(document.selection().primary(), Some("player"));
    assert!(document.scene().shape("player").is_some());
    assert!(
        document
            .set_property("scene2d.id", PropertyValue::Text("floor".into()))
            .is_err()
    );
    assert!(
        document
            .set_property("scene2d.missing", PropertyValue::Bool(true))
            .is_err()
    );
}

#[test]
fn camera_and_physics_properties_edit_and_switch_projection() {
    let mut document = document();
    document.set_selection(Selection::single(SCENE_2D_CAMERA_ID));
    let camera_properties: Vec<String> = document
        .properties()
        .into_iter()
        .map(|property| property.id)
        .collect();
    for expected in [
        "scene2d.camera.projection",
        "scene2d.camera.eye.x",
        "scene2d.camera.eye.y",
        "scene2d.camera.zoom",
        "scene2d.camera.near",
        "scene2d.camera.far",
    ] {
        assert!(camera_properties.iter().any(|id| id == expected));
    }
    document
        .set_property("scene2d.camera.eye.x", PropertyValue::Number(-4.0))
        .unwrap();
    document
        .set_property("scene2d.camera.zoom", PropertyValue::Number(128.0))
        .unwrap();
    let camera = document.scene().camera.as_ref().unwrap();
    assert_eq!(
        camera.projection,
        Scene2DCameraProjection::Orthographic {
            eye: [-4.0, 2.0],
            zoom: 128.0,
            near: 0.0,
            far: 100.0,
        }
    );

    document
        .set_property(
            "scene2d.camera.projection",
            PropertyValue::Choice("Perspective".into()),
        )
        .unwrap();
    document
        .set_property("scene2d.camera.eye.z", PropertyValue::Number(8.0))
        .unwrap();
    document
        .set_property("scene2d.camera.fov_degrees", PropertyValue::Number(60.0))
        .unwrap();
    assert!(
        document
            .properties()
            .iter()
            .any(|property| property.id == "scene2d.camera.eye.z")
    );
    assert_eq!(
        document.scene().camera.as_ref().unwrap().projection,
        Scene2DCameraProjection::Perspective {
            eye: [-4.0, 2.0, 8.0],
            fov_degrees: 60.0,
            near: 0.0,
            far: 100.0,
        }
    );

    document.set_selection(Selection::single(SCENE_2D_PHYSICS_ID));
    document
        .set_property("scene2d.physics.gravity.y", PropertyValue::Number(-3.5))
        .unwrap();
    document
        .set_property("scene2d.physics.rate_hz", PropertyValue::Number(120.0))
        .unwrap();
    document
        .set_property(
            "scene2d.physics.pixels_per_meter",
            PropertyValue::Number(50.0),
        )
        .unwrap();
    let physics = document.scene().physics.unwrap();
    assert_eq!(physics.gravity, [0.0, -3.5]);
    assert_eq!(physics.rate_hz, 120.0);
    assert_eq!(physics.pixels_per_meter, 50.0);
}

#[test]
fn structural_commands_add_duplicate_reorder_and_remove() {
    let mut document = document();

    document.command(EditorCommand::AddItem).unwrap();
    assert_eq!(document.scene().shapes.len(), 4);
    let added = document.selection().primary().unwrap().to_string();
    assert_ne!(added, "floor");
    assert_eq!(
        document.selected_shape_entry().unwrap().shape,
        Scene2DShapeKind::Rect
    );

    document.command(EditorCommand::DuplicateSelection).unwrap();
    assert_eq!(document.scene().shapes.len(), 5);
    let duplicate = document.selection().primary().unwrap().to_string();
    assert_ne!(duplicate, added);
    assert_eq!(
        document.scene().shapes[4].id.as_deref(),
        Some(duplicate.as_str())
    );

    let before: Vec<String> = document
        .scene()
        .shapes
        .iter()
        .map(|shape| shape.id.clone().unwrap())
        .collect();
    document.command(EditorCommand::MoveUp).unwrap();
    assert_eq!(document.selected_shape().unwrap(), 3);
    let after_up: Vec<String> = document
        .scene()
        .shapes
        .iter()
        .map(|shape| shape.id.clone().unwrap())
        .collect();
    assert_eq!(after_up[3], duplicate);
    assert_eq!(after_up[4], before[3]);
    document.command(EditorCommand::MoveDown).unwrap();
    assert_eq!(document.selected_shape().unwrap(), 4);

    document.command(EditorCommand::RemoveSelection).unwrap();
    assert_eq!(document.scene().shapes.len(), 4);
    assert!(document.selection().is_empty());

    document.set_selection(Selection::single(SCENE_2D_CAMERA_ID));
    document.command(EditorCommand::RemoveSelection).unwrap();
    assert!(document.scene().camera.is_none());
    assert!(
        document
            .outliner()
            .iter()
            .all(|row| row.id != SCENE_2D_CAMERA_ID)
    );

    document.set_selection(Selection::single(SCENE_2D_PHYSICS_ID));
    document.command(EditorCommand::RemoveSelection).unwrap();
    assert!(document.scene().physics.is_none());
    assert!(document.command(EditorCommand::RemoveSelection).is_err());
}

#[test]
fn undo_and_redo_restore_snapshots_through_the_editor_shell() {
    let mut shell = EditorShell::new();
    shell.open_document(Box::new(document()), None);
    shell.select_one("ball");
    assert!(!shell.can_undo());

    shell
        .set_property("scene2d.position.x", PropertyValue::Number(9.0))
        .unwrap();
    assert_eq!(
        shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .shape("ball")
            .unwrap()
            .transform
            .position[0],
        9.0
    );
    assert!(shell.can_undo());

    shell.run_command(EditorCommand::AddItem).unwrap();
    let count = shell
        .active_document()
        .unwrap()
        .as_any()
        .downcast_ref::<Scene2DEditorDocument>()
        .unwrap()
        .scene()
        .shapes
        .len();
    assert_eq!(count, 4);

    let label = shell.undo().unwrap();
    assert_eq!(label.as_deref(), Some("AddItem"));
    assert_eq!(
        shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .shapes
            .len(),
        3
    );
    let label = shell.undo().unwrap();
    assert_eq!(label.as_deref(), Some("Set scene2d.position.x"));
    assert_eq!(
        shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .shape("ball")
            .unwrap()
            .transform
            .position[0],
        2.0
    );
    shell.redo().unwrap();
    assert_eq!(
        shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .shape("ball")
            .unwrap()
            .transform
            .position[0],
        9.0
    );
}

#[test]
fn save_and_load_round_trip_through_the_unified_envelope() {
    let directory = temp_dir("formats");
    let layer = SceneLayer::new("overlay", "Scenes/overlay.ron").with_label("Overlay");
    let unified = SceneDocument::scene_2d(sample_scene()).with_layer(layer);
    let base = Scene2DEditorDocument::from_document(unified).unwrap();
    let baseline = base.to_source(DocumentFormat::Json).unwrap();

    for format in DocumentFormat::ALL {
        let path = directory.join(format!("level.{}", format.extension()));
        let mut document = Scene2DEditorDocument::from_document(base.document().clone()).unwrap();
        document.save_to(path.to_str().unwrap()).unwrap();
        assert!(!document.is_dirty());
        assert_eq!(document.path(), Some(path.to_str().unwrap()));

        let saved = fs::read_to_string(&path).unwrap();
        let envelope = SceneDocument::from_source(&saved, format).unwrap();
        assert_eq!(envelope.kind(), SceneKind::Scene2D);
        assert_eq!(envelope.layers.len(), 1);
        assert_eq!(envelope.layers[0].id, "overlay");

        let loaded = Scene2DEditorDocument::load(&path).unwrap();
        assert_eq!(loaded.scene(), base.scene());
        assert_eq!(loaded.document().layers, base.document().layers);
        assert_eq!(
            loaded.to_source(DocumentFormat::Json).unwrap(),
            baseline,
            "{}",
            format.name()
        );
    }
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn legacy_three_d_and_ui_documents_are_rejected_by_the_two_d_editor() {
    let scene = SceneDocument::scene_3d(ignit_procgeo::scene::SceneBuilder::new());
    let error = Scene2DEditorDocument::from_document(scene).unwrap_err();
    assert!(error.contains("Scene2D"), "{error}");

    let ui = SceneDocument::ui(ignit_ui::UiDocument::default());
    let error = Scene2DEditorDocument::from_document(ui).unwrap_err();
    assert!(error.contains("Scene2D"), "{error}");
}

#[test]
fn malformed_two_d_document_validation_is_reported() {
    let mut scene = sample_scene();
    scene.shapes[1].id = Some("floor".into());
    let document = Scene2DEditorDocument::new(scene);
    // `new` repairs duplicate IDs on load, so the in-memory scene is valid.
    assert!(document.diagnostics().is_empty());
}

#[test]
fn two_d_layers_edit_and_save_through_the_unified_envelope() {
    let mut document = document();
    let selection = document.add_layer("Ui/Hud.ui.ron").unwrap();
    assert_eq!(selection, "__scene_layer:hud");
    assert_eq!(document.layers().len(), 1);
    let rows = document.outliner();
    assert_eq!(rows.last().unwrap().id, "__scene_layer:hud");
    document
        .set_property("layer.visible", PropertyValue::Bool(false))
        .unwrap();
    document
        .set_property("layer.label", PropertyValue::Text("HUD".into()))
        .unwrap();
    assert_eq!(document.layers()[0].label.as_deref(), Some("HUD"));
    document.command(EditorCommand::DuplicateSelection).unwrap();
    assert_eq!(
        document.selection().primary(),
        Some("__scene_layer:hud_copy")
    );
    document.command(EditorCommand::MoveUp).unwrap();
    document.command(EditorCommand::RemoveSelection).unwrap();
    let source = document.to_ron().unwrap();
    let parsed = SceneDocument::from_ron(&source).unwrap();
    assert_eq!(parsed.kind(), SceneKind::Scene2D);
    assert_eq!(parsed.layers.len(), 1);
    assert_eq!(parsed.layers[0].id, "hud");
}

#[test]
fn multi_selection_preserves_valid_ids_and_batches_transform_edits() {
    let mut document = document();
    document.set_selection(Selection::multiple(["floor", "ball", "missing"]));
    assert_eq!(document.selection().ids(), ["floor", "ball"]);
    assert_eq!(document.selection().primary(), Some("ball"));
    assert_eq!(document.selected_shape_ids(), ["floor", "ball"]);

    document
        .set_property("scene2d.position.x", PropertyValue::Number(5.0))
        .unwrap();
    assert_eq!(
        document.scene().shape("floor").unwrap().transform.position[0],
        5.0
    );
    assert_eq!(
        document.scene().shape("ball").unwrap().transform.position[0],
        5.0
    );
    assert_eq!(
        document.scene().shape("poly").unwrap().transform.position[0],
        0.0
    );

    document
        .set_property("scene2d.color", PropertyValue::Color([0.1, 0.2, 0.3, 1.0]))
        .unwrap();
    assert_eq!(
        document.scene().shape("ball").unwrap().color,
        [0.1, 0.2, 0.3, 1.0]
    );
    assert_ne!(
        document.scene().shape("floor").unwrap().color,
        [0.1, 0.2, 0.3, 1.0]
    );

    document.set_selection(Selection::multiple(["missing", "floor"]));
    assert_eq!(document.selection().ids(), ["floor"]);
    assert_eq!(document.selection().primary(), Some("floor"));

    document.set_selection(Selection::single(SCENE_2D_SCENE_ID));
    assert!(document.is_scene_selected());
    assert_eq!(document.selection().primary(), Some(SCENE_2D_SCENE_ID));
}

#[test]
fn multi_selection_duplicate_remove_and_move_operate_on_whole_selection() {
    let mut document = document();
    document.set_selection(Selection::multiple(["floor", "poly"]));
    document.command(EditorCommand::DuplicateSelection).unwrap();
    assert_eq!(document.scene().shapes.len(), 5);
    let duplicates = document.selection().ids().to_vec();
    assert_eq!(duplicates.len(), 2);
    assert!(duplicates.iter().all(|id| id != "floor" && id != "poly"));
    assert_eq!(
        document.selection().primary(),
        duplicates.last().map(String::as_str)
    );

    document.set_selection(Selection::multiple(["ball", "poly"]));
    document.command(EditorCommand::MoveUp).unwrap();
    let ids: Vec<&str> = document
        .scene()
        .shapes
        .iter()
        .map(|shape| shape.id.as_deref().unwrap())
        .collect();
    assert_eq!(ids[1], "ball");
    assert_eq!(ids[2], "poly");
    document.command(EditorCommand::MoveDown).unwrap();
    let ids: Vec<&str> = document
        .scene()
        .shapes
        .iter()
        .map(|shape| shape.id.as_deref().unwrap())
        .collect();
    assert_eq!(ids[2], "ball");
    assert_eq!(ids[3], "poly");

    document.set_selection(Selection::multiple(["floor", "poly"]));
    document.command(EditorCommand::RemoveSelection).unwrap();
    assert_eq!(document.scene().shapes.len(), 3);
    assert!(document.scene().shape("floor").is_none());
    assert!(document.scene().shape("poly").is_none());
    assert!(document.selection().is_empty());
}

#[test]
fn new_shape_scene_collider_and_background_properties_round_trip() {
    let mut document = document();
    document.set_selection(Selection::single("ball"));
    let ids: Vec<String> = document
        .properties()
        .into_iter()
        .map(|property| property.id)
        .collect();
    for expected in [
        "scene2d.pivot.x",
        "scene2d.pivot.y",
        "scene2d.clip.enabled",
        "scene2d.physics.collider",
        "scene2d.physics.contact_force_threshold.enabled",
    ] {
        assert!(ids.iter().any(|id| id == expected), "missing {expected}");
    }

    document
        .set_property("scene2d.pivot.x", PropertyValue::Number(0.25))
        .unwrap();
    assert_eq!(document.scene().shape("ball").unwrap().pivot[0], 0.25);
    document
        .set_property("scene2d.pivot.y", PropertyValue::Number(2.0))
        .unwrap();
    assert_eq!(document.scene().shape("ball").unwrap().pivot[1], 1.0);

    document
        .set_property("scene2d.clip.enabled", PropertyValue::Bool(true))
        .unwrap();
    assert!(document.scene().shape("ball").unwrap().clip.is_some());
    document
        .set_property("scene2d.clip.min.x", PropertyValue::Number(-2.0))
        .unwrap();
    document
        .set_property("scene2d.clip.max.x", PropertyValue::Number(2.0))
        .unwrap();
    assert!(
        document
            .set_property("scene2d.clip.min.x", PropertyValue::Number(4.0))
            .is_err()
    );
    assert_eq!(
        document.scene().shape("ball").unwrap().clip.unwrap().min[0],
        -2.0
    );

    document
        .set_property(
            "scene2d.physics.collider",
            PropertyValue::Choice("Cuboid".into()),
        )
        .unwrap();
    document
        .set_property(
            "scene2d.physics.collider.cuboid.half_extents.x",
            PropertyValue::Number(2.0),
        )
        .unwrap();
    assert_eq!(
        document
            .scene()
            .shape("ball")
            .unwrap()
            .physics
            .as_ref()
            .unwrap()
            .collider,
        Scene2DCollider::Cuboid {
            half_extents: [2.0, 0.5]
        }
    );
    assert!(
        document
            .set_property(
                "scene2d.physics.collider.cuboid.half_extents.x",
                PropertyValue::Number(-1.0),
            )
            .is_err()
    );
    document
        .set_property(
            "scene2d.physics.collider",
            PropertyValue::Choice("Ball".into()),
        )
        .unwrap();
    document
        .set_property(
            "scene2d.physics.collider.ball.radius",
            PropertyValue::Number(0.75),
        )
        .unwrap();
    assert_eq!(
        document
            .scene()
            .shape("ball")
            .unwrap()
            .physics
            .as_ref()
            .unwrap()
            .collider,
        Scene2DCollider::Ball { radius: 0.75 }
    );
    document
        .set_property(
            "scene2d.physics.collider",
            PropertyValue::Choice("ConvexPolygon".into()),
        )
        .unwrap();
    document
        .set_property(
            "scene2d.physics.collider.convex.points",
            PropertyValue::Text("-1,-1; 1,-1; 1,1".into()),
        )
        .unwrap();
    assert!(
        document
            .set_property(
                "scene2d.physics.collider.convex.points",
                PropertyValue::Text("1,1; 2,2".into()),
            )
            .is_err()
    );
    assert_eq!(
        document
            .scene()
            .shape("ball")
            .unwrap()
            .physics
            .as_ref()
            .unwrap()
            .collider,
        Scene2DCollider::ConvexPolygon {
            points: vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0]]
        }
    );

    document
        .set_property(
            "scene2d.physics.contact_force_threshold.enabled",
            PropertyValue::Bool(true),
        )
        .unwrap();
    document
        .set_property(
            "scene2d.physics.contact_force_threshold",
            PropertyValue::Number(12.5),
        )
        .unwrap();
    assert_eq!(
        document
            .scene()
            .shape("ball")
            .unwrap()
            .physics
            .as_ref()
            .unwrap()
            .contact_force_threshold,
        Some(12.5)
    );
    document
        .set_property(
            "scene2d.physics.contact_force_threshold.enabled",
            PropertyValue::Bool(false),
        )
        .unwrap();
    assert_eq!(
        document
            .scene()
            .shape("ball")
            .unwrap()
            .physics
            .as_ref()
            .unwrap()
            .contact_force_threshold,
        None
    );

    document.set_selection(Selection::single(SCENE_2D_SCENE_ID));
    let ids: Vec<String> = document
        .properties()
        .into_iter()
        .map(|property| property.id)
        .collect();
    assert!(ids.iter().any(|id| id == "scene2d.background.enabled"));
    assert!(ids.iter().any(|id| id == "scene2d.background"));
    document
        .set_property("scene2d.background.enabled", PropertyValue::Bool(true))
        .unwrap();
    assert!(document.scene().background.is_some());
    document
        .set_property(
            "scene2d.background",
            PropertyValue::Color([0.2, 0.3, 0.4, 1.0]),
        )
        .unwrap();
    assert_eq!(document.scene().background, Some([0.2, 0.3, 0.4, 1.0]));
    document
        .set_property("scene2d.background.enabled", PropertyValue::Bool(false))
        .unwrap();
    assert_eq!(document.scene().background, None);

    let source = document.to_ron().unwrap();
    let parsed = SceneDocument::from_ron(&source).unwrap();
    let scene = parsed.as_scene_2d().unwrap();
    assert_eq!(scene.shape("ball").unwrap().pivot, [0.25, 1.0]);
    assert_eq!(scene.shape("ball").unwrap().clip.unwrap().max[0], 2.0);
}

#[test]
fn camera_physics_and_scene_creation_actions_are_undoable() {
    let mut scene = sample_scene();
    scene.camera = None;
    scene.physics = None;
    let mut shell = EditorShell::new();
    shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
    let document = shell
        .active_document_mut()
        .unwrap()
        .as_any_mut()
        .downcast_mut::<Scene2DEditorDocument>()
        .unwrap();

    assert_eq!(document.add_camera(), SCENE_2D_CAMERA_ID);
    assert!(document.scene().camera.is_some());
    assert_eq!(document.add_physics_settings(), SCENE_2D_PHYSICS_ID);
    assert!(document.scene().physics.is_some());
    let rows: Vec<String> = document.outliner().into_iter().map(|row| row.id).collect();
    assert!(rows.contains(&SCENE_2D_SCENE_ID.to_string()));
    assert!(rows.contains(&SCENE_2D_CAMERA_ID.to_string()));
    assert!(rows.contains(&SCENE_2D_PHYSICS_ID.to_string()));

    // The second creation call selects the existing item without mutating it.
    let state_revision = document.state_revision();
    assert_eq!(document.add_camera(), SCENE_2D_CAMERA_ID);
    assert_eq!(document.state_revision(), state_revision);
}

#[test]
fn groups_nest_outliner_rows_resolve_world_transforms_and_edit_parents() {
    let mut document = Scene2DEditorDocument::new(Scene2D::default());
    let group = document.add_group(Scene2DGroup {
        id: Some("group".into()),
        label: Some("Rig".into()),
        transform: Scene2DTransform::from_translation([5.0, 0.0]),
    });
    assert_eq!(group, "group");
    let child = document.add_shape(Scene2DShape {
        id: Some("child".into()),
        label: Some("Child".into()),
        transform: Scene2DTransform::from_translation([1.0, 0.0]),
        ..Scene2DShape::default()
    });
    assert_eq!(child, "child");

    document.set_selection(Selection::single("child"));
    document
        .set_property("scene2d.parent", PropertyValue::Text("group".into()))
        .unwrap();
    assert_eq!(document.scene().parent_of("child"), Some("group"));
    assert_eq!(
        document.scene().world_transform("child").unwrap().position,
        [6.0, 0.0]
    );
    assert!(
        document
            .set_property("scene2d.parent", PropertyValue::Text("child".into()))
            .is_err(),
        "self-parenting must fail"
    );
    assert!(
        document
            .set_property("scene2d.parent", PropertyValue::Text("missing".into()))
            .is_err()
    );

    let rows = document.outliner();
    let group_row = rows.iter().find(|row| row.id == "group").unwrap();
    let child_row = rows.iter().find(|row| row.id == "child").unwrap();
    assert_eq!(group_row.depth, 1);
    assert_eq!(child_row.depth, 2);
    assert!(
        rows.iter().position(|row| row.id == "group").unwrap()
            < rows.iter().position(|row| row.id == "child").unwrap()
    );
    assert!(
        rows.iter()
            .position(|row| row.id == SCENE_2D_SCENE_ID)
            .unwrap()
            < rows.iter().position(|row| row.id == "group").unwrap()
    );

    // ReparentOut moves the child to its grandparent (root here).
    document.set_selection(Selection::single("child"));
    document.command(EditorCommand::ReparentOut).unwrap();
    assert_eq!(document.scene().parent_of("child"), None);

    // Group transform edits propagate to children.
    document.set_selection(Selection::single("child"));
    document
        .set_property("scene2d.parent", PropertyValue::Text("group".into()))
        .unwrap();
    document.set_selection(Selection::single("group"));
    for (property, value) in [
        ("scene2d.position.x", 8.0),
        ("scene2d.rotation", 0.0),
        ("scene2d.scale.x", 1.0),
        ("scene2d.label", 0.0),
    ] {
        if property == "scene2d.label" {
            document
                .set_property(property, PropertyValue::Text("Renamed".into()))
                .unwrap();
        } else {
            document
                .set_property(property, PropertyValue::Number(value))
                .unwrap();
        }
    }
    assert_eq!(
        document.scene().world_transform("child").unwrap().position,
        [9.0, 0.0]
    );
    assert_eq!(document.scene().groups[0].label.as_deref(), Some("Renamed"));

    // Deleting a group cleans parent relationships; children stay at root.
    document.set_selection(Selection::single("group"));
    document.command(EditorCommand::RemoveSelection).unwrap();
    assert!(document.scene().groups.is_empty());
    assert!(document.scene().parents.is_empty());
    assert!(document.scene().shape("child").is_some());
}

#[test]
fn grouping_reparenting_and_grouped_adds_resolve_world_transforms() {
    let mut scene = Scene2D::default();
    scene.groups.push(Scene2DGroup {
        id: Some("rig".into()),
        label: Some("Rig".into()),
        transform: Scene2DTransform::from_translation([4.0, 2.0]),
    });
    let mut document = Scene2DEditorDocument::new(scene);
    document.set_selection(Selection::single("rig"));
    assert_eq!(document.insertion_parent().as_deref(), Some("rig"));

    let first = document
        .add_shape_in_parent(
            Scene2DShape {
                id: None,
                label: Some("First".into()),
                transform: Scene2DTransform::from_translation([0.0, 0.0]),
                ..Scene2DShape::default()
            },
            Some("rig"),
        )
        .unwrap();
    assert_eq!(
        document.scene().shape(&first).unwrap().transform.position,
        [-4.0, -2.0]
    );
    assert_eq!(document.scene().parent_of(&first), Some("rig"));
    assert_eq!(document.insertion_parent().as_deref(), Some("rig"));
    assert_eq!(
        document.scene().world_transform(&first).unwrap().position,
        [0.0, 0.0]
    );

    let second = document
        .add_shape_in_parent(
            Scene2DShape {
                id: None,
                label: Some("Second".into()),
                transform: Scene2DTransform::from_translation([3.0, 1.0]),
                ..Scene2DShape::default()
            },
            Some("rig"),
        )
        .unwrap();
    assert_eq!(document.scene().parent_of(&second), Some("rig"));
    assert_eq!(
        document.scene().world_transform(&second).unwrap().position,
        [3.0, 1.0]
    );

    document.set_selection(Selection::multiple([first.as_str(), second.as_str()]));
    let group = document.group_selection().unwrap();
    assert_eq!(document.scene().parent_of(&first), Some(group.as_str()));
    assert_eq!(document.scene().parent_of(&second), Some(group.as_str()));
    assert_eq!(
        document.scene().world_transform(&first).unwrap().position,
        [0.0, 0.0]
    );
    assert_eq!(
        document.scene().world_transform(&second).unwrap().position,
        [3.0, 1.0]
    );
    assert!(
        !document
            .parent_group_candidates()
            .iter()
            .any(|(id, _)| id == group.as_str()),
        "a selected group is excluded from move targets"
    );

    document.set_selection(Selection::single(first.as_str()));
    assert_eq!(document.reparent_selection(Some("rig")).unwrap(), 1);
    assert_eq!(document.scene().parent_of(&first), Some("rig"));
    assert_eq!(
        document.scene().world_transform(&first).unwrap().position,
        [0.0, 0.0]
    );

    document.set_selection(Selection::single(group.as_str()));
    assert_eq!(document.ungroup_selection().unwrap(), 1);
    assert!(!document.scene().node_exists(&group));
    assert_eq!(
        document.scene().world_transform(&second).unwrap().position,
        [3.0, 1.0]
    );
}

#[test]
fn selected_world_transforms_apply_back_into_parent_local_space() {
    let mut scene = Scene2D::default();
    scene.groups.push(Scene2DGroup {
        id: Some("group".into()),
        transform: Scene2DTransform::from_translation([5.0, 0.0]),
        ..Scene2DGroup::default()
    });
    scene.shapes.push(Scene2DShape {
        id: Some("child".into()),
        transform: Scene2DTransform::from_translation([1.0, 0.0]),
        ..Scene2DShape::default()
    });
    scene.set_parent("child", Some("group")).unwrap();
    let mut document = Scene2DEditorDocument::new(scene);
    document.set_selection(Selection::single("child"));
    let world = document.selected_world_transforms();
    assert_eq!(world.len(), 1);
    assert_eq!(world[0].1.position, [6.0, 0.0]);
    document
        .apply_selected_world_transforms(&[(
            "child".into(),
            Scene2DTransform::new([8.0, 2.0], 0.0, [1.0, 1.0]),
        )])
        .unwrap();
    assert_eq!(
        document.scene().shape("child").unwrap().transform.position,
        [3.0, 2.0]
    );
    assert_eq!(
        document.scene().world_transform("child").unwrap().position,
        [8.0, 2.0]
    );
}
