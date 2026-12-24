//! Layer helper, data-level resolver, and UI layer spawn integration tests.

use ignit_2d::Scene2D;
use ignit_ecs::World;
use ignit_editor::PropertyValue;
use ignit_procgeo::scene::SceneBuilder;
use ignit_scene_document::layers::{
    layer_for_path, layer_selection_id, move_selected, outliner_items, remove_selected,
    set_property,
};
use ignit_scene_document::{
    MemorySceneSource, SceneDocument, SceneKind, SceneLayer, resolve_scene_document,
    resolve_scene_document_data, spawn_resolved_ui_layers,
};
use ignit_ui::{UiDocument, UiDocumentNode, UiLayout, UiRect, UiSize, UiView};

fn ui_document() -> UiDocument {
    UiDocument {
        version: ignit_ui::UI_DOCUMENT_VERSION,
        roots: vec![
            UiDocumentNode::new("hud")
                .layout(UiLayout::column().size(320.0, 180.0))
                .child(UiDocumentNode::new("title").text("HUD")),
        ],
    }
}

#[test]
fn layer_helpers_edit_validate_duplicate_reorder_and_remove() {
    let mut layers = vec![
        SceneLayer::new("hud", "Ui/Hud.ui.ron").with_label("HUD"),
        SceneLayer::new("menu", "Scenes/menu.ron"),
    ];
    let selection = layer_selection_id("hud");
    let properties = set_property(
        &mut layers,
        &selection,
        "layer.label",
        &PropertyValue::Text("Overlay".into()),
    )
    .unwrap();
    assert!(properties);
    assert_eq!(layers[0].label.as_deref(), Some("Overlay"));
    assert!(
        set_property(
            &mut layers,
            &selection,
            "layer.path",
            &PropertyValue::Text("../escape.ron".into()),
        )
        .is_err()
    );
    assert!(
        set_property(
            &mut layers,
            &selection,
            "layer.visible",
            &PropertyValue::Bool(false),
        )
        .unwrap()
    );
    assert!(!layers[0].visible);
    assert!(
        set_property(
            &mut layers,
            &selection,
            "layer.id",
            &PropertyValue::Text("menu".into()),
        )
        .is_err()
    );
    assert!(
        set_property(
            &mut layers,
            &selection,
            "layer.id",
            &PropertyValue::Text("overlay".into()),
        )
        .unwrap()
    );
    let selection = layer_selection_id("overlay");
    assert!(move_selected(&mut layers, &selection, 1));
    assert_eq!(layers[1].id, "overlay");
    let duplicate = ignit_scene_document::layers::duplicate(&mut layers, &selection).unwrap();
    assert_eq!(duplicate, layer_selection_id("overlay_copy"));
    assert!(remove_selected(&mut layers, &selection));
    assert_eq!(layers.len(), 2);
    let rows = outliner_items(&layers);
    assert!(rows[0].label.contains("[layer]"));
    assert!(rows[0].is_last == (rows.len() == 1));

    let path = "Ui/Hud.ui.ron";
    let added = layer_for_path(&layers, path);
    assert_eq!(added.id, "hud");
    assert_eq!(added.path, path);
}

#[test]
fn data_resolver_rejects_cycles_using_owner_path_and_resolves_nested_ui() {
    let source = MemorySceneSource::new()
        .insert_scene("Scenes/hud.ron", &SceneDocument::ui(ui_document()))
        .unwrap()
        .insert_scene(
            "Scenes/root.ron",
            &SceneDocument::scene_3d(SceneBuilder::new())
                .with_layer(SceneLayer::new("hud", "Scenes/hud.ron")),
        )
        .unwrap();
    let resolved = resolve_scene_document("Scenes/root.ron", &source).unwrap();
    assert_eq!(resolved.layer_count(), 1);

    let cycle = SceneDocument::scene_3d(SceneBuilder::new())
        .with_layer(SceneLayer::new("self", "Scenes/root.ron"));
    let error = resolve_scene_document_data(cycle, Some("Scenes/root.ron"), &source)
        .expect_err("direct self-reference must fail");
    assert!(error.to_string().contains("cannot reference itself"));

    let nested = MemorySceneSource::new()
        .insert_scene("Scenes/root.ron", &resolved.document)
        .unwrap()
        .insert_scene("Scenes/hud.ron", &SceneDocument::ui(ui_document()))
        .unwrap();
    let data = resolve_scene_document_data(
        SceneDocument::scene_2d(Scene2D::default())
            .with_layer(SceneLayer::new("hud", "Scenes/hud.ron")),
        Some("Scenes/root.ron"),
        &nested,
    )
    .unwrap();
    assert_eq!(data.document.kind(), SceneKind::Scene2D);
    assert_eq!(data.layers[0].scene.document.kind(), SceneKind::Ui);
}

#[test]
fn spawned_ui_layers_are_namespaced_fitted_and_visible_only_when_enabled() {
    let ui = ui_document();
    let resolved = resolve_scene_document_data(
        SceneDocument::scene_3d(SceneBuilder::new()).with_layers(vec![
            SceneLayer::new("hud", "Scenes/hud.ron"),
            SceneLayer::new("hidden", "Scenes/menu.ron").with_visible(false),
        ]),
        Some("Scenes/root.ron"),
        &MemorySceneSource::new()
            .insert_scene("Scenes/hud.ron", &SceneDocument::ui(ui.clone()))
            .unwrap()
            .insert_scene("Scenes/menu.ron", &SceneDocument::ui(ui))
            .unwrap(),
    )
    .unwrap();
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let spawned = spawn_resolved_ui_layers(
        &mut world,
        &resolved,
        "preview",
        "layer_",
        UiRect::new(10.0, 20.0, 400.0, 300.0),
        -1,
    )
    .unwrap();
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0].layer.id, "hud");
    let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
    assert!(forest.find(&"layer_0__hud".into()).is_some());
    assert!(forest.find(&"layer_0__title".into()).is_some());
    assert!(forest.find(&"hud".into()).is_none());
    drop(forest);
    let root = spawned[0].roots[0];
    let view = world
        .get_component_store::<UiView>()
        .and_then(|store| store.get_component(root.index).copied())
        .expect("view");
    assert!(view.visible);
    assert_eq!(view.order, -1);
    assert!((view.scale - 1.25).abs() < 1.0e-4);
    let fitted = UiView::fit_in(
        UiRect::new(10.0, 20.0, 400.0, 300.0),
        UiSize::new(320.0, 180.0),
        -1,
    );
    assert!((view.offset.x - fitted.offset.x).abs() < 1.0e-4);
    assert_eq!(fitted.size, UiSize::new(320.0, 180.0));

    ignit_ui::despawn_document(&mut world, "preview");
    assert!(
        world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&"layer_0__hud".into())
            .is_none()
    );
    assert_eq!(ignit_scene_document::has_visible_ui_layers(&resolved), true);
}
