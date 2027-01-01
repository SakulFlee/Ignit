//! Unified scene document, legacy compatibility, layer resolver, and 2D model
//! integration tests.

use std::fs;
use std::path::PathBuf;

use ignit_2d::document::{
    Scene2D, Scene2DCamera, Scene2DCollider, Scene2DMotion, Scene2DPhysics, Scene2DPhysicsSettings,
    Scene2DShape, Scene2DShapeKind, Scene2DTransform,
};
use ignit_2d::{ShapeGeometry, ShapeKind};
use ignit_procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneCamera, SceneEnvironment, SceneMaterial, SceneShape,
    TransformDef,
};
use ignit_scene_document::{
    MemorySceneSource, SCENE_DOCUMENT_VERSION, SceneDocument, SceneDocumentError, SceneKind,
    SceneLayer, resolve_scene_document, validate_scene_layers,
};
use ignit_serialization::DocumentFormat;
use ignit_ui::{UiDocument, UiDocumentNode, UiLayout};

fn asset_path(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn temp_dir(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "ignit-scene-document-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn sample_3d() -> SceneBuilder {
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
        id: Some("cube".into()),
        label: Some("Cube".into()),
        shape: SceneShape::Box {
            size: [1.0, 1.0, 1.0],
        },
        material: "red".into(),
        transform: TransformDef::default(),
        material_override: None,
        physics: None,
    });
    scene.camera = Some(SceneCamera::default());
    scene.environment = Some(SceneEnvironment::default());
    scene
}

fn sample_2d() -> Scene2D {
    Scene2D {
        groups: Vec::new(),
        parents: Vec::new(),
        shapes: vec![
            Scene2DShape {
                id: Some("floor".into()),
                label: Some("Floor".into()),
                shape: Scene2DShapeKind::Rect,
                size: [10.0, 1.0],
                transform: Scene2DTransform::from_translation([0.0, -2.0]),
                color: [0.2, 0.3, 0.4, 1.0],
                z: -2.0,
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("ball".into()),
                label: Some("Ball".into()),
                shape: Scene2DShapeKind::Circle,
                size: [1.0, 1.0],
                transform: Scene2DTransform::new([2.0, 3.0], 0.5, [1.0, 1.0]),
                color: [0.9, 0.2, 0.2, 1.0],
                z: 3.0,
                physics: Some(Scene2DPhysics {
                    motion: Scene2DMotion::Dynamic,
                    collider: Scene2DCollider::Ball { radius: 0.5 },
                    friction: 0.8,
                    restitution: 0.4,
                    ..Scene2DPhysics::default()
                }),
                ..Scene2DShape::default()
            },
            Scene2DShape {
                id: Some("poly".into()),
                label: None,
                shape: Scene2DShapeKind::Polygon { edges: 6 },
                size: [2.0, 2.0],
                color: [0.1, 0.8, 0.2, 0.75],
                pivot: [0.0, 0.0],
                clip: Some(ignit_2d::Scene2DClipRect {
                    min: [-5.0, -5.0],
                    max: [5.0, 5.0],
                }),
                ..Scene2DShape::default()
            },
        ],
        camera: Some(Scene2DCamera::orthographic_at([1.0, 2.0], 64.0)),
        physics: Some(Scene2DPhysicsSettings::default()),
        background: Some([0.05, 0.06, 0.08, 1.0]),
    }
}

fn sample_ui() -> UiDocument {
    UiDocument {
        version: ignit_ui::UI_DOCUMENT_VERSION,
        roots: vec![
            UiDocumentNode::new("screen")
                .layout(UiLayout::column().size(320.0, 180.0))
                .child(UiDocumentNode::new("title").text("Scene document")),
        ],
    }
}

fn json_value<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn unified_documents_round_trip_through_every_format() {
    for document in [
        SceneDocument::scene_3d(sample_3d()).with_layers(vec![
            SceneLayer::new("props", "Scenes/props.ron").with_label("Props"),
        ]),
        SceneDocument::scene_2d(sample_2d()).with_layer(
            SceneLayer::new("background", "Scenes/background.json")
                .with_label("Background")
                .with_visible(false),
        ),
        SceneDocument::ui(sample_ui()),
    ] {
        let baseline = json_value(&document);
        for format in DocumentFormat::ALL {
            let source = document
                .to_source(format)
                .unwrap_or_else(|error| panic!("{}: {error}", format.name()));
            let parsed = SceneDocument::from_source(&source, format)
                .unwrap_or_else(|error| panic!("{}: {error}\n{source}", format.name()));
            assert_eq!(json_value(&parsed), baseline, "{}", format.name());
            assert_eq!(parsed.kind(), document.kind(), "{}", format.name());
            assert_eq!(
                parsed.layer_count(),
                document.layer_count(),
                "{}",
                format.name()
            );
        }
    }
}

#[test]
fn legacy_scene_builder_and_ui_documents_load_in_every_format() {
    let legacy_scene = sample_3d();
    let legacy_ui = sample_ui();
    let expected_scene = json_value(&legacy_scene);
    let expected_ui = json_value(&legacy_ui);

    for format in DocumentFormat::ALL {
        let scene_source = format.serialize(&legacy_scene).unwrap();
        let loaded_scene = SceneDocument::from_source(&scene_source, format)
            .unwrap_or_else(|error| panic!("scene {}: {error}", format.name()));
        assert_eq!(loaded_scene.kind(), SceneKind::Scene3D, "{}", format.name());
        assert_eq!(
            json_value(loaded_scene.as_scene_3d().unwrap()),
            expected_scene,
            "{}",
            format.name()
        );

        let ui_source = format.serialize(&legacy_ui).unwrap();
        let ui_path = format!("Assets/hud.ui.{}", format.extension());
        for (label, loaded_ui) in [
            ("auto", SceneDocument::from_source(&ui_source, format)),
            (
                "path hint",
                SceneDocument::from_source_for_path(&ui_source, &ui_path),
            ),
        ] {
            let loaded =
                loaded_ui.unwrap_or_else(|error| panic!("ui {label} {}: {error}", format.name()));
            assert_eq!(loaded.kind(), SceneKind::Ui, "{label} {}", format.name());
            assert_eq!(
                json_value(loaded.as_ui().unwrap()),
                expected_ui,
                "{label} {}",
                format.name()
            );
        }
    }
}

#[test]
fn example_legacy_fixtures_load_with_the_expected_kind() {
    let editor_scene =
        fs::read_to_string(asset_path("Examples/editor/Assets/Scenes/scene_demo.ron")).unwrap();
    let scene = SceneDocument::from_source(&editor_scene, DocumentFormat::Ron).unwrap();
    assert_eq!(scene.kind(), SceneKind::Scene3D);
    assert_eq!(scene.as_scene_3d().unwrap().entities.len(), 4);

    let legacy_named_ui = "UiDocument(version: 1, roots: [])";
    let named_ui = SceneDocument::from_ron(legacy_named_ui).unwrap();
    assert_eq!(named_ui.kind(), SceneKind::Ui);
    assert!(named_ui.as_ui().unwrap().roots.is_empty());

    let all_in_one = fs::read_to_string(asset_path(
        "Examples/all-in-one/Assets/Scenes/procgeo_demo.ron",
    ))
    .unwrap();
    let all_in_one_doc = SceneDocument::from_source(&all_in_one, DocumentFormat::Ron).unwrap();
    assert_eq!(all_in_one_doc.kind(), SceneKind::Scene3D);
    assert!(!all_in_one_doc.as_scene_3d().unwrap().entities.is_empty());

    for path in [
        "Examples/editor/Assets/Scenes/editor_demo.ui.ron",
        "Examples/ui/Assets/Scenes/ui_demo.ron",
    ] {
        let source = fs::read_to_string(asset_path(path)).unwrap();
        let ui = SceneDocument::from_source_for_path(&source, path).unwrap();
        assert_eq!(ui.kind(), SceneKind::Ui, "{path}");
        assert!(!ui.as_ui().unwrap().roots.is_empty(), "{path}");
    }
}

#[test]
fn saving_legacy_sources_writes_the_canonical_unified_format() {
    let legacy_ui = fs::read_to_string(asset_path(
        "Examples/editor/Assets/Scenes/editor_demo.ui.ron",
    ))
    .unwrap();
    let document =
        SceneDocument::from_source_for_path(&legacy_ui, "Assets/editor_demo.ui.ron").unwrap();
    let expected_ui = json_value(document.as_ui().unwrap());
    let directory = temp_dir("canonical-save");

    for format in DocumentFormat::ALL {
        let path = directory.join(format!("converted.{}", format.extension()));
        document.save(&path).unwrap();

        let saved = fs::read_to_string(&path).unwrap();
        let loaded = SceneDocument::load(&path).unwrap();
        assert_eq!(loaded.kind(), SceneKind::Ui, "{}", format.name());
        assert_eq!(
            json_value(loaded.as_ui().unwrap()),
            expected_ui,
            "{}",
            format.name()
        );

        // The saved file is a unified envelope, not the legacy root struct.
        match format {
            DocumentFormat::Ron => {
                assert!(saved.contains("kind:"), "RON missing kind:\n{saved}");
                assert!(saved.contains("content:"), "RON missing content:\n{saved}");
            }
            DocumentFormat::Json => {
                let value: serde_json::Value = serde_json::from_str(&saved).unwrap();
                assert!(value.get("kind").is_some());
                assert!(value.get("content").is_some());
            }
            DocumentFormat::Toml => {
                assert!(saved.contains("kind ="), "TOML missing kind:\n{saved}");
                assert!(saved.contains("content"), "TOML missing content:\n{saved}");
            }
            DocumentFormat::Yaml => {
                assert!(saved.contains("kind:"), "YAML missing kind:\n{saved}");
                assert!(saved.contains("content:"), "YAML missing content:\n{saved}");
            }
        }
    }
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn malformed_unified_documents_do_not_fall_back_to_empty_legacy_ui() {
    let source = r#"{"version": 1, "kind": "Scene3D", "content": {"Scene3D": "not a scene"}}"#;
    let error = SceneDocument::from_source(source, DocumentFormat::Json).unwrap_err();
    assert!(matches!(error, SceneDocumentError::Parse { .. }), "{error}");
}

#[test]
fn version_and_kind_mismatch_are_rejected() {
    let mut document = SceneDocument::scene_3d(sample_3d());
    document.version = SCENE_DOCUMENT_VERSION + 1;
    assert!(matches!(
        SceneDocument::from_source(&document.to_ron().unwrap(), DocumentFormat::Ron),
        Err(SceneDocumentError::UnsupportedVersion { .. })
    ));

    let mut document = SceneDocument::scene_3d(sample_3d());
    document.kind = SceneKind::Scene2D;
    assert!(matches!(
        SceneDocument::from_source(&document.to_ron().unwrap(), DocumentFormat::Ron),
        Err(SceneDocumentError::KindMismatch { .. })
    ));
}

#[test]
fn layer_validation_rejects_duplicates_bad_paths_and_self_references() {
    let mut document = SceneDocument::scene_2d(sample_2d());
    document.layers = vec![
        SceneLayer::new("one", "Scenes/one.ron"),
        SceneLayer::new("one", "Scenes/two.ron"),
    ];
    assert!(matches!(
        document.validate(),
        Err(SceneDocumentError::DuplicateLayerId { .. })
    ));

    for (path, expected_fragment) in [
        ("", "empty"),
        (" Scenes/a.ron", "whitespace"),
        ("/Scenes/a.ron", "relative"),
        ("Scenes\\a.ron", "forward slashes"),
        ("Scenes/../a.ron", "traversal"),
        ("Scenes//a.ron", "traversal"),
    ] {
        let layers = vec![SceneLayer::new("bad", path)];
        let error = validate_scene_layers(&layers, None).unwrap_err();
        assert!(
            matches!(error, SceneDocumentError::InvalidLayerPath { .. }),
            "{path}: expected invalid path, got {error}"
        );
        assert!(
            error.to_string().contains(expected_fragment),
            "{path}: {error}"
        );
    }

    let mut empty_id = SceneDocument::scene_2d(sample_2d());
    empty_id.layers = vec![SceneLayer::new("  ", "Scenes/a.ron")];
    assert!(matches!(
        empty_id.validate(),
        Err(SceneDocumentError::InvalidLayer { .. })
    ));

    let mut self_ref = SceneDocument::scene_2d(sample_2d());
    self_ref.layers = vec![SceneLayer::new("self", "Scenes/root.ron")];
    assert_eq!(self_ref.validate().unwrap(), ());
    assert!(matches!(
        self_ref.validate_with_path("Scenes/root.ron"),
        Err(SceneDocumentError::SelfReference { .. })
    ));
}

#[test]
fn resolver_loads_nested_layers_in_order_including_hidden_layers() {
    let leaf = SceneDocument::scene_2d(sample_2d());
    let shared = SceneDocument::scene_3d(sample_3d());
    let child = SceneDocument::scene_2d(sample_2d()).with_layers(vec![
        SceneLayer::new("leaf", "Scenes/leaf.ron").with_visible(false),
        SceneLayer::new("shared", "Scenes/shared.ron"),
    ]);
    let root = SceneDocument::scene_3d(sample_3d()).with_layers(vec![
        SceneLayer::new("child", "Scenes/child.ron").with_label("Child"),
        SceneLayer::new("shared", "Scenes/shared.ron"),
    ]);

    let source = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &root)
        .unwrap()
        .insert_scene("Scenes/child.ron", &child)
        .unwrap()
        .insert_scene("Scenes/leaf.ron", &leaf)
        .unwrap()
        .insert_scene("Scenes/shared.ron", &shared)
        .unwrap();

    let resolved = resolve_scene_document("Scenes/root.ron", &source).unwrap();
    assert_eq!(resolved.path, "Scenes/root.ron");
    assert_eq!(resolved.layers.len(), 2);
    assert_eq!(resolved.layers[0].layer.id, "child");
    assert_eq!(resolved.layers[0].layer.label.as_deref(), Some("Child"));
    assert_eq!(resolved.layers[1].layer.id, "shared");
    assert_eq!(resolved.layers[0].scene.layers.len(), 2);
    assert_eq!(resolved.layers[0].scene.layers[0].layer.id, "leaf");
    assert!(!resolved.layers[0].scene.layers[0].layer.visible);
    assert_eq!(
        resolved.layers[0].scene.layers[0].scene.path,
        "Scenes/leaf.ron"
    );
    assert_eq!(resolved.scene_count(), 5);
    assert_eq!(resolved.layer_count(), 4);
    assert!(resolved.layer("shared").is_some());
    assert!(resolved.layer("missing").is_none());
}

#[test]
fn resolver_reports_missing_self_and_cycle_references() {
    let missing_root = SceneDocument::scene_2d(sample_2d())
        .with_layer(SceneLayer::new("missing", "Scenes/missing.ron"));
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &missing_root)
        .unwrap();
    match resolve_scene_document("Scenes/root.ron", &source).unwrap_err() {
        SceneDocumentError::MissingScene {
            path,
            referenced_by,
            layer_id,
        } => {
            assert_eq!(path, "Scenes/missing.ron");
            assert_eq!(referenced_by.as_deref(), Some("Scenes/root.ron"));
            assert_eq!(layer_id.as_deref(), Some("missing"));
        }
        other => panic!("expected missing scene, got {other}"),
    }

    let missing_root_source = MemorySceneSource::new();
    assert!(matches!(
        resolve_scene_document("Scenes/root.ron", &missing_root_source),
        Err(SceneDocumentError::MissingScene {
            referenced_by: None,
            layer_id: None,
            ..
        })
    ));

    let child_with_missing = SceneDocument::scene_2d(sample_2d())
        .with_layer(SceneLayer::new("nested", "Scenes/nested/missing.ron"));
    let parent = SceneDocument::scene_2d(sample_2d())
        .with_layer(SceneLayer::new("child", "Scenes/child.ron"));
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &parent)
        .unwrap()
        .insert_scene("Scenes/child.ron", &child_with_missing)
        .unwrap();
    match resolve_scene_document("Scenes/root.ron", &source).unwrap_err() {
        SceneDocumentError::MissingScene {
            path,
            referenced_by,
            layer_id,
        } => {
            assert_eq!(path, "Scenes/nested/missing.ron");
            assert_eq!(referenced_by.as_deref(), Some("Scenes/child.ron"));
            assert_eq!(layer_id.as_deref(), Some("nested"));
        }
        other => panic!("expected nested missing scene, got {other}"),
    }

    let self_ref =
        SceneDocument::scene_2d(sample_2d()).with_layer(SceneLayer::new("self", "Scenes/self.ron"));
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/self.ron", &self_ref)
        .unwrap();
    assert!(matches!(
        resolve_scene_document("Scenes/self.ron", &source),
        Err(SceneDocumentError::SelfReference { .. })
    ));

    let a =
        SceneDocument::scene_2d(sample_2d()).with_layer(SceneLayer::new("to_b", "Scenes/b.ron"));
    let b =
        SceneDocument::scene_2d(sample_2d()).with_layer(SceneLayer::new("to_c", "Scenes/c.ron"));
    let c =
        SceneDocument::scene_2d(sample_2d()).with_layer(SceneLayer::new("to_a", "Scenes/a.ron"));
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/a.ron", &a)
        .unwrap()
        .insert_scene("Scenes/b.ron", &b)
        .unwrap()
        .insert_scene("Scenes/c.ron", &c)
        .unwrap();
    match resolve_scene_document("Scenes/a.ron", &source).unwrap_err() {
        SceneDocumentError::LayerCycle { chain } => {
            assert_eq!(
                chain,
                vec![
                    "Scenes/a.ron".to_string(),
                    "Scenes/b.ron".to_string(),
                    "Scenes/c.ron".to_string(),
                    "Scenes/a.ron".to_string(),
                ]
            );
        }
        other => panic!("expected layer cycle, got {other}"),
    }
}

#[test]
fn resolver_accepts_shared_dag_layers_and_legacy_targets() {
    let legacy_ui = fs::read_to_string(asset_path(
        "Examples/editor/Assets/Scenes/editor_demo.ui.ron",
    ))
    .unwrap();
    let root = SceneDocument::scene_3d(sample_3d()).with_layers(vec![
        SceneLayer::new("shared_a", "Scenes/shared.ron"),
        SceneLayer::new("shared_b", "Scenes/shared.ron"),
        SceneLayer::new("hud", "Scenes/hud.ui.ron"),
    ]);
    let shared = SceneDocument::scene_2d(sample_2d());
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &root)
        .unwrap()
        .insert_scene("Scenes/shared.ron", &shared)
        .unwrap()
        .insert_source("Scenes/hud.ui.ron", legacy_ui);

    let resolved = resolve_scene_document("Scenes/root.ron", &source).unwrap();
    assert_eq!(resolved.layers.len(), 3);
    assert_eq!(resolved.layers[2].scene.document.kind(), SceneKind::Ui);
    assert_eq!(resolved.scene_count(), 4);
    assert_eq!(resolved.layer_count(), 3);
}

#[test]
fn two_d_shape_semantics_match_shape_geometry() {
    let scene = sample_2d();
    let floor = &scene.shapes[0];
    assert_eq!(
        floor.geometry(),
        ShapeGeometry::quad(cgmath::Vector2::new(10.0, 1.0))
    );
    assert_eq!(
        scene.shapes[1].geometry(),
        ShapeGeometry::new(ShapeKind::Circle, cgmath::Vector2::new(1.0, 1.0))
    );
    assert_eq!(
        scene.shapes[2].geometry(),
        ShapeGeometry::new(ShapeKind::Polygon(6), cgmath::Vector2::new(2.0, 2.0))
    );
    assert_eq!(floor.pivot_offset().x, 0.0);
    assert_eq!(scene.shapes[2].pivot_offset().x, 1.0);
    let _ = Scene2DShape::new(Scene2DShapeKind::Triangle, [1.0, 2.0], [1.0; 4]);
}

#[test]
fn in_memory_closure_source_works() {
    let root =
        SceneDocument::scene_2d(sample_2d()).with_layer(SceneLayer::new("leaf", "Scenes/leaf.ron"));
    let leaf = SceneDocument::scene_2d(Scene2D::default());
    let root_text = root.to_ron().unwrap();
    let leaf_text = leaf.to_ron().unwrap();
    let resolved = resolve_scene_document("Scenes/root.ron", &|path: &str| match path {
        "Scenes/root.ron" => Ok(root_text.clone()),
        "Scenes/leaf.ron" => Ok(leaf_text.clone()),
        other => Err(SceneDocumentError::MissingScene {
            path: other.into(),
            referenced_by: None,
            layer_id: None,
        }),
    })
    .unwrap();
    assert_eq!(resolved.layers[0].scene.path, "Scenes/leaf.ron");
}

#[test]
fn all_in_one_two_d_physics_scene_loads() {
    let path = asset_path("Examples/all-in-one/Assets/Scenes/physics_2d.ron");
    let source = std::fs::read_to_string(&path).expect("physics_2d.ron asset");
    let document =
        SceneDocument::from_source_for_path(&source, &path).expect("physics_2d.ron parses");
    document.validate().expect("physics_2d.ron is valid");
    let scene = document.as_scene_2d().expect("Scene2D content");
    assert_eq!(scene.shapes.len(), 14);
    assert!(
        scene
            .shapes
            .iter()
            .filter(|shape| shape.physics.is_some())
            .count()
            == 14
    );
    assert_eq!(
        scene.physics,
        Some(ignit_2d::Scene2DPhysicsSettings {
            gravity: [0.0, -9.81],
            rate_hz: 60.0,
            pixels_per_meter: 100.0,
        })
    );
    assert!(scene.camera.is_some());
    let trigger = scene.shape("trigger").expect("sensor trigger");
    assert!(
        trigger
            .physics
            .as_ref()
            .is_some_and(|physics| physics.sensor)
    );
}
