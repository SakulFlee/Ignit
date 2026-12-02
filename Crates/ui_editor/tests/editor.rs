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
    let tabbed = world
        .get_component_store::<ignit_ui::UiDockTabbed>()
        .unwrap();
    assert!(tabbed.get_component(outliner.index).is_some());
    assert!(tabbed.get_component(themes.index).is_some());
    let inspector = forest.find(&"editor_inspector".into()).unwrap();
    assert!(tabbed.get_component(inspector.index).is_none());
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
fn dock_pointer_interactions_complete() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = UiFallbackTextMeasure;
    ignit_ui::update(&mut world, &mut text);

    let splitter = world
        .get_resource::<UiDockState>()
        .unwrap()
        .regions
        .splitters
        .first()
        .cloned()
        .expect("dock splitter");
    let point = ignit_ui::UiPoint::new(
        splitter.rect.x + splitter.rect.width * 0.5,
        splitter.rect.y + splitter.rect.height * 0.5,
    );
    press(&mut world, &mut text, point);
    release(&mut world, &mut text, point);

    let outliner = {
        let forest = world.get_resource::<UiForest>().unwrap();
        forest.find(&"editor_outliner".into()).unwrap()
    };
    let title = {
        let computed = world
            .get_component_store::<ignit_ui::UiComputed>()
            .unwrap()
            .get_component(outliner.index)
            .copied()
            .unwrap()
            .rect;
        ignit_ui::UiPoint::new(title_center_x(&computed), computed.y + 10.0)
    };
    press(&mut world, &mut text, title);
    let moved = ignit_ui::UiPoint::new(title.x + 24.0, title.y + 24.0);
    move_pointer(&mut world, &mut text, moved);
    release(&mut world, &mut text, moved);
}

fn title_center_x(rect: &ignit_ui::UiRect) -> f32 {
    rect.x + rect.width * 0.5
}

fn press(world: &mut World, text: &mut UiFallbackTextMeasure, point: ignit_ui::UiPoint) {
    let mut input = world
        .get_resource::<ignit_ui::UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    input.pointer = point;
    input.primary_pressed = true;
    input.primary_down = true;
    world.insert_resource(input);
    ignit_ui::update(world, text);
}

fn move_pointer(world: &mut World, text: &mut UiFallbackTextMeasure, point: ignit_ui::UiPoint) {
    let mut input = world
        .get_resource::<ignit_ui::UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    input.pointer = point;
    input.primary_pressed = false;
    input.primary_down = true;
    world.insert_resource(input);
    ignit_ui::update(world, text);
}

fn release(world: &mut World, text: &mut UiFallbackTextMeasure, point: ignit_ui::UiPoint) {
    let mut input = world
        .get_resource::<ignit_ui::UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    input.pointer = point;
    input.primary_pressed = false;
    input.primary_down = false;
    input.primary_released = true;
    world.insert_resource(input);
    ignit_ui::update(world, text);
}

#[test]
fn clicking_a_dock_tab_updates_the_layout() {
    let mut world = World::new();
    ignit_ui::init(&mut world);
    let mut dock = UiDockState::default();
    install_dock_state(&mut dock, None);
    world.insert_resource(dock);
    let root = build_editor_chrome(1440.0, 900.0);
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = UiFallbackTextMeasure;
    ignit_ui::update(&mut world, &mut text);

    let strip = {
        let forest = world.get_resource::<UiForest>().unwrap();
        let entity = forest.find(&"__dock_tabs:0".into()).unwrap();
        let computed = world
            .get_component_store::<ignit_ui::UiComputed>()
            .unwrap()
            .get_component(entity.index)
            .copied()
            .unwrap()
            .rect;
        ignit_ui::UiPoint::new(computed.x + computed.width * 0.75, computed.y + 12.0)
    };
    press(&mut world, &mut text, strip);
    release(&mut world, &mut text, strip);
    ignit_ui::update(&mut world, &mut text);

    let state = world.get_resource::<UiDockState>().unwrap();
    let tab_leaf = state
        .regions
        .leaves
        .iter()
        .find(|leaf| leaf.path == vec![0])
        .expect("outliner tab leaf");
    assert_eq!(tab_leaf.active, 1);
    let forest = world.get_resource::<UiForest>().unwrap();
    let outliner = forest.find(&"editor_outliner".into()).unwrap();
    let themes = forest.find(&"editor_themes".into()).unwrap();
    let styles = world.get_component_store::<ignit_ui::UiStyle>().unwrap();
    assert_eq!(
        styles
            .get_component(outliner.index)
            .and_then(|style| style.visible),
        Some(false)
    );
    assert_eq!(
        styles
            .get_component(themes.index)
            .and_then(|style| style.visible),
        Some(true)
    );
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
