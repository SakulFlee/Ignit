//! Integration tests for the editor chrome and dock layout.

use ignit_ecs::World;
use ignit_ui::{UiBuilder, UiDockState, UiFallbackTextMeasure, UiForest, UiViewportRect};
use ignit_ui_editor::{build_editor_chrome, install_dock_state};

#[test]
fn example_editor_document_parses() {
    let source = include_str!("../../../Examples/ui-editor/Assets/Scenes/editor_demo.ui.ron");
    let document = ignit_ui::UiDocument::from_ron(source).unwrap();
    document.validate().unwrap();
    assert!(!document.roots.is_empty());
}

#[test]
fn editor_chrome_builds_with_every_panel() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let forest = world.get_resource::<UiForest>().unwrap();
    for panel in [
        "editor_outliner",
        "editor_themes",
        "editor_inspector",
        "editor_diagnostics",
    ] {
        assert!(forest.find(&panel.into()).is_some(), "missing {panel}");
    }
}

#[test]
fn dock_layout_reserves_a_centre_viewport() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = UiFallbackTextMeasure;
    ignit_ui::update(&mut world, &mut text);

    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap();
    assert!(viewport.valid);
    assert!(viewport.width > 0.0);
    assert!(viewport.height > 0.0);
    assert!(viewport.width < 1440.0);
    assert!(viewport.height < 900.0);
}

#[test]
fn docked_tabs_let_the_tab_strip_control_visibility() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = UiFallbackTextMeasure;
    ignit_ui::update(&mut world, &mut text);
    ignit_ui::update(&mut world, &mut text);

    let forest = world.get_resource::<UiForest>().unwrap();
    let outliner = forest.find(&"editor_outliner".into()).unwrap();
    let themes = forest.find(&"editor_themes".into()).unwrap();
    let docked = world.get_component_store::<ignit_ui::UiDocked>().unwrap();
    assert!(docked.get_component(outliner.index).is_some());
    assert!(docked.get_component(themes.index).is_some());
    let styles = world.get_component_store::<ignit_ui::UiStyle>().unwrap();
    let outliner_visible = styles
        .get_component(outliner.index)
        .and_then(|style| style.visible)
        .unwrap_or(true);
    let themes_visible = styles
        .get_component(themes.index)
        .and_then(|style| style.visible)
        .unwrap_or(true);
    assert_ne!(outliner_visible, themes_visible);
}

#[test]
fn editor_panels_are_positioned_by_the_dock_tree() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = UiFallbackTextMeasure;
    ignit_ui::update(&mut world, &mut text);
    ignit_ui::update(&mut world, &mut text);

    let forest = world.get_resource::<UiForest>().unwrap();
    let outliner = forest.find(&"editor_outliner".into()).unwrap();
    let inspector = forest.find(&"editor_inspector".into()).unwrap();
    let layouts = world.get_component_store::<ignit_ui::UiLayout>().unwrap();
    let outliner = layouts.get_component(outliner.index).unwrap();
    let inspector = layouts.get_component(inspector.index).unwrap();
    assert!(outliner.position == ignit_ui::UiPosition::Absolute);
    assert!(inspector.position == ignit_ui::UiPosition::Absolute);
    assert!(matches!(outliner.width, ignit_ui::UiDimension::Length(_)));
    assert!(matches!(inspector.width, ignit_ui::UiDimension::Length(_)));
}
