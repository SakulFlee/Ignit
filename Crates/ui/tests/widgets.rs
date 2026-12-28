//! Integration tests for UI widget state machines, docking, and interaction routing.

use ignit_ecs::{Entity, World};
use ignit_ui::{
    UiBuilder, UiClipboardResource, UiColor, UiComputed, UiCursorIcon, UiDimension, UiDirty,
    UiDockLayout, UiDockNode, UiDockState, UiDockTabbed, UiDocumentNode, UiDrawCommand, UiDrawList,
    UiEdges, UiFocusState, UiForest, UiInputCapture, UiInputState, UiLayout, UiPoint, UiRect,
    UiSize, UiStyle, UiText, UiTextMeasure, UiTextStyle, UiTheme, UiThemes, UiView, UiWidget,
    UiWidgetSpec, init, update,
};

struct TenPixelMeasure;

impl UiTextMeasure for TenPixelMeasure {
    fn measure(&mut self, text: &str, style: &UiTextStyle, max_width: Option<f32>) -> UiSize {
        ignit_ui::UiFallbackTextMeasure.measure(text, style, max_width)
    }

    fn cursor_index(
        &mut self,
        text: &str,
        _style: &UiTextStyle,
        _max_width: f32,
        x: f32,
        _y: f32,
    ) -> usize {
        let index = ((x / 10.0).round().max(0.0) as usize).min(text.chars().count());
        text.char_indices()
            .nth(index)
            .map(|(offset, _)| offset)
            .unwrap_or(text.len())
    }
}

fn build(world: &mut World, id: &str, widget: UiWidgetSpec) -> Entity {
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(20.0).gap(8.0))
        .child(
            UiDocumentNode::new(id)
                .layout(UiLayout::default().size(240.0, 32.0))
                .widget(widget)
                .focusable(),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(world).unwrap();
    world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&id.into())
        .unwrap()
}

fn rect(world: &World, entity: Entity) -> UiComputed {
    *world
        .get_component_store::<UiComputed>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
}

fn computed(world: &World, id: &str) -> UiComputed {
    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&id.into())
        .unwrap();
    rect(world, entity)
}

fn set_view_size(world: &mut World, id: &str, width: f32, height: f32) {
    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&id.into())
        .unwrap();
    let views = world
        .get_component_store_mut::<UiView>()
        .expect("view store");
    views
        .get_mut_store()
        .get_component_mut(entity.index)
        .expect("root view")
        .size = UiSize::new(width, height);
}

#[test]
fn toggle_and_checkbox_flip_on_click() {
    for widget in [
        UiWidgetSpec::Toggle { on: false },
        UiWidgetSpec::Checkbox { checked: false },
    ] {
        let mut world = World::new();
        init(&mut world);
        let entity = build(&mut world, "control", widget);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        update(&mut world, &mut text);
        let rect = rect(&world, entity);
        let input = UiInputState {
            pointer: UiPoint::new(rect.rect.x + 10.0, rect.rect.y + 10.0),
            primary_down: true,
            primary_pressed: true,
            ..Default::default()
        };
        world.insert_resource(input.clone());
        update(&mut world, &mut text);
        let mut input = world
            .get_resource::<UiInputState>()
            .map(|input| (*input).clone())
            .unwrap();
        input.primary_down = false;
        input.primary_pressed = false;
        input.primary_released = true;
        world.insert_resource(input);
        update(&mut world, &mut text);
        // A stale click must not replay and toggle the widget back off.
        update(&mut world, &mut text);

        let widget = world
            .get_component_store::<UiWidget>()
            .unwrap()
            .get_component(entity.index)
            .cloned()
            .unwrap();
        match &widget.spec {
            UiWidgetSpec::Toggle { on } => assert!(*on),
            UiWidgetSpec::Checkbox { checked } => assert!(*checked),
            _ => panic!("unexpected widget"),
        }
    }
}

#[test]
fn slider_updates_while_dragging() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "slider",
        UiWidgetSpec::Slider {
            value: 0.0,
            min: 0.0,
            max: 100.0,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.rect.x + rect.rect.width * 0.5, rect.rect.y + 10.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.rect.x + rect.rect.width * 0.75, rect.rect.y + 10.0),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    let UiWidgetSpec::Slider { value, .. } = &widget.spec else {
        panic!("unexpected widget");
    };
    assert!(*value > 70.0);
}

#[test]
fn overlapping_floating_windows_only_drag_the_top_one() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("root").layout(UiLayout::column().size(400.0, 300.0));
    for id in ["back", "front"] {
        root = root.child(
            UiDocumentNode::new(id)
                .layout(
                    UiLayout::default()
                        .size(200.0, 150.0)
                        .absolute()
                        .inset(UiEdges::all(UiDimension::Length(10.0))),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: id.into(),
                    open: true,
                }),
        );
    }
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(60.0, 20.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let dragging = |world: &World, id: &str| {
        let entity = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&id.into())
            .unwrap();
        world
            .get_component_store::<UiWidget>()
            .unwrap()
            .get_component(entity.index)
            .unwrap()
            .dragging
    };
    assert!(!dragging(&world, "back"), "the lower window must stay put");
    assert!(dragging(&world, "front"), "the top window owns the drag");
}

#[test]
fn clipped_slider_does_not_respond_to_pointer() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::column().size(300.0, 300.0))
        .child(
            UiDocumentNode::new("scroll")
                .layout(UiLayout::default().width(200.0).height(80.0))
                .scroll()
                .child(
                    UiDocumentNode::new("spacer")
                        .layout(UiLayout::default().height(120.0).shrink(0.0)),
                )
                .child(
                    UiDocumentNode::new("slider")
                        .layout(UiLayout::default().size(200.0, 24.0).shrink(0.0))
                        .widget(UiWidgetSpec::Slider {
                            value: 0.5,
                            min: 0.0,
                            max: 1.0,
                        }),
                ),
        );
    root.view = Some(UiView::new(300.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let scroll = computed(&world, "scroll").rect;
    let slider = computed(&world, "slider").rect;
    assert!(
        slider.y >= scroll.y + scroll.height,
        "slider starts clipped"
    );

    world.insert_resource(UiInputState {
        pointer: UiPoint::new(slider.x + 10.0, slider.y + 10.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"slider".into())
        .unwrap();
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert!(!widget.dragging);
    let UiWidgetSpec::Slider { value, .. } = widget.spec else {
        panic!("unexpected widget");
    };
    assert_eq!(value, 0.5);
}

#[test]
fn text_box_edits_when_focused() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text",
        UiWidgetSpec::TextBox {
            value: String::new(),
            placeholder: "Type".into(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    world.insert_resource(UiInputState {
        text: "hello".into(),
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiText>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .value
        .clone();
    assert_eq!(value, "hello");
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    let UiWidgetSpec::TextBox { value, .. } = &widget.spec else {
        panic!("unexpected widget");
    };
    assert_eq!(value, "hello");
}

#[test]
fn only_text_fields_capture_game_text_input() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(20.0).gap(8.0))
        .child(
            UiDocumentNode::new("button")
                .layout(UiLayout::default().size(200.0, 30.0))
                .text("Button")
                .focusable()
                .widget(UiWidgetSpec::Button {
                    label: "Button".into(),
                }),
        )
        .child(
            UiDocumentNode::new("text")
                .layout(UiLayout::default().size(200.0, 30.0))
                .widget(UiWidgetSpec::TextBox {
                    value: String::new(),
                    placeholder: String::new(),
                    multiline: false,
                    numeric: false,
                    drag_step: None,
                    drag_min: None,
                    drag_max: None,
                    drag_integer: false,
                    read_only: false,
                })
                .focusable(),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let click = |world: &mut World, id: &str, text: &mut dyn UiTextMeasure| {
        let rect = computed(world, id).rect;
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(rect.x + 5.0, rect.y + 5.0),
            primary_down: true,
            primary_pressed: true,
            ..Default::default()
        });
        update(world, text);
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(rect.x + 5.0, rect.y + 5.0),
            primary_released: true,
            ..Default::default()
        });
        update(world, text);
    };

    click(&mut world, "button", &mut text);
    let capture = world.get_resource::<UiInputCapture>().unwrap().clone();
    assert!(capture.keyboard, "the button still owns keyboard focus");
    assert!(
        !capture.text,
        "a focused button or label must not mask game hotkeys"
    );

    click(&mut world, "text", &mut text);
    assert!(
        world.get_resource::<UiInputCapture>().unwrap().text,
        "a focused text field owns text input"
    );
}

#[test]
fn numeric_text_box_rejects_non_numeric_input() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "numeric",
        UiWidgetSpec::TextBox {
            value: String::new(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    world.insert_resource(UiInputState {
        text: "a1.-2e, 3x".into(),
        ..Default::default()
    });
    update(&mut world, &mut text);

    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    let UiWidgetSpec::TextBox { value, .. } = &widget.spec else {
        panic!("unexpected widget");
    };
    assert_eq!(value, "1.-2e, 3");
}

#[test]
fn numeric_field_wheel_steps_and_clamps_value() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "number",
        UiWidgetSpec::TextBox {
            value: "0.95".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(0.25),
            drag_min: Some(0.0),
            drag_max: Some(1.0),
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.rect.x + 20.0, rect.rect.y + 12.0),
        wheel: UiPoint::new(0.0, -1.0),
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(value, "1");
}

#[test]
fn shift_accelerates_numeric_field_wheel() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "number_shift_wheel",
        UiWidgetSpec::TextBox {
            value: "0.0".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(0.5),
            drag_min: Some(-100.0),
            drag_max: Some(100.0),
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.rect.x + 20.0, rect.rect.y + 12.0),
        wheel: UiPoint::new(0.0, -1.0),
        modifiers: ignit_ui::UiModifiers {
            shift: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    // One notch is a quarter step; Shift multiplies it by 4 to +0.5.
    assert_eq!(value, "0.5");
}

#[test]
fn numeric_field_drag_acts_like_an_invisible_slider() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "number_drag",
        UiWidgetSpec::TextBox {
            value: "0.0".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(0.5),
            drag_min: Some(-10.0),
            drag_max: Some(10.0),
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    let pointer = UiPoint::new(rect.rect.x + 20.0, rect.rect.y + 12.0);
    world.insert_resource(UiInputState {
        pointer,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(pointer.x + 48.0, pointer.y),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(pointer.x + 48.0, pointer.y),
        primary_released: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    // 48 px / 24 px per step * 0.5 step = +1.0
    assert_eq!(value, "1");
}

#[test]
fn shift_accelerates_numeric_field_drag() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "number_shift_drag",
        UiWidgetSpec::TextBox {
            value: "0.0".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(0.5),
            drag_min: Some(-100.0),
            drag_max: Some(100.0),
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    let pointer = UiPoint::new(rect.rect.x + 20.0, rect.rect.y + 12.0);
    world.insert_resource(UiInputState {
        pointer,
        primary_down: true,
        primary_pressed: true,
        modifiers: ignit_ui::UiModifiers {
            shift: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(pointer.x + 48.0, pointer.y),
        primary_down: true,
        modifiers: ignit_ui::UiModifiers {
            shift: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    // 48 px / 24 px * 0.5 step * 4x shift = +4.0
    assert_eq!(value, "4");
}

#[test]
fn numeric_integer_field_rounds_wheel_and_drag_steps() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "integer",
        UiWidgetSpec::TextBox {
            value: "2".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(1.0),
            drag_min: Some(0.0),
            drag_max: Some(10.0),
            drag_integer: true,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    let pointer = UiPoint::new(rect.rect.x + 20.0, rect.rect.y + 12.0);
    world.insert_resource(UiInputState {
        pointer,
        wheel: UiPoint::new(0.0, -1.0),
        ..Default::default()
    });
    update(&mut world, &mut text);
    let wheel_value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(wheel_value, "3");

    world.insert_resource(UiInputState {
        pointer,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(pointer.x + 12.0, pointer.y),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(pointer.x + 12.0, pointer.y),
        primary_released: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let drag_value = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .and_then(|widget| match &widget.spec {
            UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    // 12 px / 24 px per step * 1.0 step = +0.5, rounded to the next integer.
    assert_eq!(drag_value, "4");
}

#[test]
fn ron_showcase_document_parses() {
    let source = include_str!("../../../Examples/ui/Assets/Scenes/ui_demo.ron");
    let document = ignit_ui::UiDocument::from_ron(source).expect("showcase RON parses");
    document.validate().expect("showcase RON IDs");
    let mut world = World::new();
    init(&mut world);
    ignit_ui::spawn_document(&mut world, &document, Some("showcase")).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    assert!(
        world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&"ron_title".into())
            .is_some()
    );
}

#[test]
fn widget_paint_commands_are_appended() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "progress",
        UiWidgetSpec::ProgressBar { value: 0.5 },
    );
    let _ = entity;
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    assert!(
        draw.commands
            .iter()
            .any(|command| matches!(command, UiDrawCommand::Rect { .. }))
    );
    assert!(
        world
            .get_resource::<UiFocusState>()
            .unwrap()
            .focused
            .is_none()
    );
}

#[test]
fn text_box_backspace_deletes_a_character() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text_backspace",
        UiWidgetSpec::TextBox {
            value: "abc".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Backspace],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiText>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .value
        .clone();
    assert_eq!(value, "ab");
}

#[test]
fn multiline_text_box_inserts_newlines_without_submitting() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text_multiline",
        UiWidgetSpec::TextBox {
            value: "one\ntwo".into(),
            placeholder: String::new(),
            multiline: true,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Enter],
        ..Default::default()
    });
    update(&mut world, &mut text);

    let value = world
        .get_component_store::<UiText>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .value
        .clone();
    assert_eq!(value, "one\ntwo\n");
    let submitted = world
        .get_resource::<ignit_ecs::Events<ignit_ui::UiEvent>>()
        .is_some_and(|events| {
            events
                .read()
                .any(|event| matches!(event, ignit_ui::UiEvent::Submit { .. }))
        });
    assert!(!submitted);
}

#[test]
fn multiline_text_box_moves_between_lines() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text_lines",
        UiWidgetSpec::TextBox {
            value: "ab\ncd".into(),
            placeholder: String::new(),
            multiline: true,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);

    for (key, expected) in [
        (ignit_ui::UiKey::ArrowUp, 2),
        (ignit_ui::UiKey::ArrowDown, 5),
        (ignit_ui::UiKey::Home, 3),
        (ignit_ui::UiKey::End, 5),
    ] {
        world.insert_resource(UiInputState {
            keys_pressed: vec![key],
            ..Default::default()
        });
        update(&mut world, &mut text);
        let cursor = world
            .get_component_store::<UiWidget>()
            .unwrap()
            .get_component(entity.index)
            .unwrap()
            .cursor;
        assert_eq!(cursor, expected);
    }
}

#[test]
fn multiline_text_box_pages_up_and_down() {
    let mut world = World::new();
    init(&mut world);
    let value = (0..12)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut root = UiDocumentNode::new("page_text_root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(20.0))
        .child(
            UiDocumentNode::new("text_pages")
                .layout(UiLayout::default().width(240.0).height(60.0))
                .widget(UiWidgetSpec::TextBox {
                    value,
                    placeholder: String::new(),
                    multiline: true,
                    numeric: false,
                    drag_step: None,
                    drag_min: None,
                    drag_max: None,
                    drag_integer: false,
                    read_only: false,
                })
                .focusable(),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"text_pages".into())
        .unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::End],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let end = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .cursor;

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::PageUp],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let up = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .cursor;
    assert!(up < end, "PageUp cursor {up} >= {end}");

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::PageDown],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let down = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .cursor;
    assert!(down > up, "PageDown cursor {down} <= {up}");
}

#[test]
fn multiline_text_box_scrolls_vertically() {
    let mut world = World::new();
    init(&mut world);
    let value = (0..15)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut root = UiDocumentNode::new("scroll_text_root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(20.0))
        .child(
            UiDocumentNode::new("text_scroll_y")
                .layout(UiLayout::default().width(240.0).height(50.0))
                .widget(UiWidgetSpec::TextBox {
                    value,
                    placeholder: String::new(),
                    multiline: true,
                    numeric: false,
                    drag_step: None,
                    drag_min: None,
                    drag_max: None,
                    drag_integer: false,
                    read_only: false,
                })
                .focusable(),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"text_scroll_y".into())
        .unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    update(&mut world, &mut text);

    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert!(widget.scroll_y > 0.0, "scroll_y was {}", widget.scroll_y);
}

#[test]
fn text_box_arrows_home_end_and_word_selection() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text_keys",
        UiWidgetSpec::TextBox {
            value: "hello world".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::ArrowLeft, ignit_ui::UiKey::ArrowLeft],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(widget.cursor, 9);
    assert_eq!(
        world.get_resource::<UiFocusState>().unwrap().focused,
        Some(entity)
    );

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Home],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(widget.cursor, 0);

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::End],
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(widget.cursor, 11);

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::ArrowLeft],
        modifiers: ignit_ui::UiModifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!((widget.anchor, widget.cursor), (11, 6));
}

#[test]
fn text_box_drag_beyond_the_edge_scrolls() {
    let mut world = World::new();
    init(&mut world);
    let value = "abcdefghij".repeat(10);
    let entity = build(
        &mut world,
        "text_scroll_select",
        UiWidgetSpec::TextBox {
            value: value.clone(),
            placeholder: String::new(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    let rect = rect(&world, entity);
    let y = rect.content.y + 10.0;

    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.content.x + 231.0, y),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let pressed_anchor = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .anchor;
    assert!(pressed_anchor > 0);
    for _ in 0..40 {
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(rect.content.x + 450.0, y),
            primary_down: true,
            ..Default::default()
        });
        update(&mut world, &mut text);
    }
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert!(widget.scroll_x > 0.0, "scroll was {}", widget.scroll_x);
    assert_eq!(widget.cursor, value.len());
    assert_eq!(widget.anchor, pressed_anchor);

    for _ in 0..40 {
        world.insert_resource(UiInputState {
            pointer: UiPoint::new(rect.content.x - 200.0, y),
            primary_down: true,
            ..Default::default()
        });
        update(&mut world, &mut text);
    }
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(widget.scroll_x, 0.0);
    assert_eq!(widget.cursor, 0);
}

#[test]
fn text_box_mouse_selection_copy_and_paste() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "text_selection",
        UiWidgetSpec::TextBox {
            value: "hello world".into(),
            placeholder: String::new(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        },
    );
    let mut text = TenPixelMeasure;
    update(&mut world, &mut text);
    let rect = rect(&world, entity);
    let y = rect.content.y + 10.0;

    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.content.x + 60.0, y),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.content.x + 10.0, y),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.content.x + 10.0, y),
        primary_released: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!((widget.anchor, widget.cursor), (6, 1));
    {
        let draw = world.get_resource::<UiDrawList>().unwrap();
        assert!(draw.commands.iter().any(|command| matches!(
            command,
            UiDrawCommand::Text {
                selection: Some((1, 6)),
                ..
            }
        )));
    }

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Character('c')],
        modifiers: ignit_ui::UiModifiers {
            ctrl: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    {
        let clipboard = world.get_resource::<UiClipboardResource>().unwrap();
        assert_eq!(clipboard.get_text().as_deref(), Some("ello "));
    }

    world
        .get_resource::<UiClipboardResource>()
        .unwrap()
        .set_text("XYZ".into());
    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Character('v')],
        modifiers: ignit_ui::UiModifiers {
            ctrl: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiText>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .value
        .clone();
    assert_eq!(value, "hXYZworld");
}

#[test]
fn layout_reserves_floating_window_title_chrome_unless_tabbed() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("chrome_root")
        .layout(UiLayout::column().size(400.0, 300.0))
        .child(
            UiDocumentNode::new("chrome_window")
                .layout(
                    UiLayout::column()
                        .size(200.0, 150.0)
                        .absolute()
                        .inset(UiEdges {
                            left: UiDimension::Length(20.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(30.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Chrome".into(),
                    open: true,
                })
                .child(
                    UiDocumentNode::new("chrome_content")
                        .layout(UiLayout::column().width_full().height_full()),
                ),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let window = computed(&world, "chrome_window").rect;
    let content = computed(&world, "chrome_content").rect;
    assert!(
        (content.y - (window.y + ignit_ui::FLOATING_WINDOW_TITLE_HEIGHT)).abs() < 0.5,
        "normal-flow content starts below the title bar: {window:?} vs {content:?}"
    );

    let window_entity = world
        .get_resource::<UiForest>()
        .unwrap()
        .find(&"chrome_window".into())
        .unwrap();
    let _ = world.attach_component(&window_entity, UiDockTabbed);
    let _ = world.attach_component(&window_entity, UiDirty::LAYOUT);
    update(&mut world, &mut text);
    let window = computed(&world, "chrome_window").rect;
    let content = computed(&world, "chrome_content").rect;
    assert!(
        (content.y - window.y).abs() < 0.5,
        "tabbed dock content starts at the window top: {window:?} vs {content:?}"
    );
}

#[test]
fn clicking_a_floating_window_raises_it() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("raise_root").layout(UiLayout::column().size(700.0, 500.0));
    for (id, left, top) in [("lower", 10.0, 10.0), ("upper", 120.0, 120.0)] {
        root = root.child(
            UiDocumentNode::new(id)
                .layout(
                    UiLayout::column()
                        .width(300.0)
                        .height(200.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: ignit_ui::UiDimension::Length(left),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(top),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: id.into(),
                    open: true,
                }),
        );
    }
    root.view = Some(UiView::new(700.0, 500.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let lower = computed(&world, "lower");
    let upper = computed(&world, "upper");
    assert!(upper.z_index > lower.z_index);

    world.insert_resource(UiInputState {
        pointer: UiPoint::new(lower.rect.x + 20.0, lower.rect.y + 10.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    update(&mut world, &mut text);

    let lower = computed(&world, "lower");
    let upper = computed(&world, "upper");
    assert!(
        lower.z_index > upper.z_index,
        "lower {} vs upper {}",
        lower.z_index,
        upper.z_index
    );
}

#[test]
fn programmatic_raise_window_brings_a_floating_window_to_front() {
    let mut world = World::new();
    init(&mut world);
    let mut root =
        UiDocumentNode::new("raise_api_root").layout(UiLayout::column().size(700.0, 500.0));
    for (id, left, top) in [("lower", 10.0, 10.0), ("upper", 120.0, 120.0)] {
        root = root.child(
            UiDocumentNode::new(id)
                .layout(
                    UiLayout::column()
                        .width(300.0)
                        .height(200.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: ignit_ui::UiDimension::Length(left),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(top),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: id.into(),
                    open: true,
                }),
        );
    }
    root.view = Some(UiView::new(700.0, 500.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    assert!(computed(&world, "upper").z_index > computed(&world, "lower").z_index);

    assert!(ignit_ui::raise_window(&mut world, &"lower".into()));
    update(&mut world, &mut text);
    assert!(computed(&world, "lower").z_index > computed(&world, "upper").z_index);
    assert!(!ignit_ui::raise_window(&mut world, &"missing".into()));
    assert!(!ignit_ui::raise_window(
        &mut world,
        &"raise_api_root".into()
    ));
}

#[test]
fn floating_window_resizes_from_the_grip() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("float_root")
        .layout(UiLayout::column().size(600.0, 400.0).padding(20.0))
        .child(
            UiDocumentNode::new("float_window")
                .layout(
                    UiLayout::column()
                        .width(300.0)
                        .height(200.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: ignit_ui::UiDimension::Length(10.0),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(10.0),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Float".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = computed(&world, "float_window");
    let grip = UiPoint::new(
        rect.rect.x + rect.rect.width - 5.0,
        rect.rect.y + rect.rect.height - 5.0,
    );

    world.insert_resource(UiInputState {
        pointer: grip,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(grip.x + 50.0, grip.y + 30.0),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"float_window".into())
        .unwrap();
    let layout = world
        .get_component_store::<UiLayout>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(layout.width, ignit_ui::UiDimension::Length(350.0));
    assert_eq!(layout.height, ignit_ui::UiDimension::Length(230.0));
}

fn floating_window_world() -> World {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("float_root")
        .layout(UiLayout::column().size(600.0, 400.0).padding(20.0))
        .child(
            UiDocumentNode::new("float_window")
                .layout(
                    UiLayout::column()
                        .width(300.0)
                        .height(200.0)
                        .absolute()
                        .inset(UiEdges {
                            left: UiDimension::Length(10.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(10.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Float".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    world
}

fn window_layout(world: &World, id: &str) -> UiLayout {
    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&id.into())
        .unwrap();
    world
        .get_component_store::<UiLayout>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap()
}

fn pointer_update(world: &mut World, pointer: UiPoint, primary_down: bool, primary_pressed: bool) {
    world.insert_resource(UiInputState {
        pointer,
        primary_down,
        primary_pressed,
        ..Default::default()
    });
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(world, &mut text);
}

#[test]
fn floating_window_resizes_from_the_left_and_top_edges() {
    let mut world = floating_window_world();
    let rect = computed(&world, "float_window").rect;
    let mid_x = rect.x + rect.width * 0.5;
    let mid_y = rect.y + rect.height * 0.5;

    // Left edge: dragging right moves the left inset and shrinks the width.
    pointer_update(&mut world, UiPoint::new(rect.x + 2.0, mid_y), true, true);
    pointer_update(&mut world, UiPoint::new(rect.x + 42.0, mid_y), true, false);
    let layout = window_layout(&world, "float_window");
    assert_eq!(layout.inset.left, UiDimension::Length(50.0));
    assert_eq!(layout.width, UiDimension::Length(rect.width - 40.0));

    // Start a fresh press for the top edge; the previous drag is replaced.
    let rect = computed(&world, "float_window").rect;
    pointer_update(&mut world, UiPoint::new(mid_x, rect.y + 2.0), true, true);
    pointer_update(&mut world, UiPoint::new(mid_x, rect.y + 32.0), true, false);
    let layout = window_layout(&world, "float_window");
    assert_eq!(layout.inset.top, UiDimension::Length(40.0));
    assert_eq!(layout.height, UiDimension::Length(rect.height - 30.0));

    // Release so the widget does not stay in a resize drag.
    pointer_update(&mut world, UiPoint::new(mid_x, mid_y), false, false);
}

#[test]
fn floating_window_edge_resize_clamps_to_the_minimum_size() {
    let mut world = floating_window_world();
    let rect = computed(&world, "float_window").rect;

    pointer_update(
        &mut world,
        UiPoint::new(rect.x + 2.0, rect.y + rect.height * 0.5),
        true,
        true,
    );
    pointer_update(
        &mut world,
        UiPoint::new(rect.x + rect.width + 100.0, rect.y + rect.height * 0.5),
        true,
        false,
    );

    let layout = window_layout(&world, "float_window");
    assert_eq!(
        layout.width,
        UiDimension::Length(ignit_ui::MIN_FLOATING_WINDOW_WIDTH)
    );
}

#[test]
fn floating_window_resize_cursors_follow_the_handle() {
    let mut world = floating_window_world();
    let rect = computed(&world, "float_window").rect;
    let mid_x = rect.x + rect.width * 0.5;
    let mid_y = rect.y + rect.height * 0.5;

    let handles = [
        (UiPoint::new(rect.x + 2.0, mid_y), UiCursorIcon::ResizeWest),
        (
            UiPoint::new(rect.x + rect.width - 2.0, mid_y),
            UiCursorIcon::ResizeEast,
        ),
        (UiPoint::new(mid_x, rect.y + 2.0), UiCursorIcon::ResizeNorth),
        (
            UiPoint::new(mid_x, rect.y + rect.height - 2.0),
            UiCursorIcon::ResizeSouth,
        ),
        (
            UiPoint::new(rect.x + 2.0, rect.y + 2.0),
            UiCursorIcon::ResizeNwSe,
        ),
        (
            UiPoint::new(rect.x + rect.width - 2.0, rect.y + 2.0),
            UiCursorIcon::ResizeNeSw,
        ),
        (
            UiPoint::new(rect.x + 2.0, rect.y + rect.height - 2.0),
            UiCursorIcon::ResizeNeSw,
        ),
        (
            UiPoint::new(rect.x + rect.width - 2.0, rect.y + rect.height - 2.0),
            UiCursorIcon::ResizeNwSe,
        ),
    ];

    for (point, expected) in handles {
        pointer_update(&mut world, point, false, false);
        let capture = world.get_resource::<UiInputCapture>().unwrap();
        assert_eq!(capture.cursor, Some(expected), "at {point:?}");
    }
}

#[test]
fn floating_window_resize_cursor_survives_the_drag() {
    let mut world = floating_window_world();
    let rect = computed(&world, "float_window").rect;
    let corner = UiPoint::new(rect.x + rect.width - 2.0, rect.y + rect.height - 2.0);

    pointer_update(&mut world, corner, true, true);
    pointer_update(
        &mut world,
        UiPoint::new(rect.x + rect.width + 200.0, rect.y + rect.height + 200.0),
        true,
        false,
    );

    let capture = world.get_resource::<UiInputCapture>().unwrap();
    assert_eq!(capture.cursor, Some(UiCursorIcon::ResizeNwSe));
}

#[test]
fn floating_window_close_button_does_not_read_as_a_resize_handle() {
    let mut world = floating_window_world();
    let rect = computed(&world, "float_window").rect;
    let close = UiPoint::new(rect.x + rect.width - 16.0, rect.y + 16.0);

    pointer_update(&mut world, close, false, false);

    let capture = world.get_resource::<UiInputCapture>().unwrap();
    assert!(
        !matches!(
            capture.cursor,
            Some(
                UiCursorIcon::ResizeNorth
                    | UiCursorIcon::ResizeSouth
                    | UiCursorIcon::ResizeEast
                    | UiCursorIcon::ResizeWest
                    | UiCursorIcon::ResizeNwSe
                    | UiCursorIcon::ResizeNeSw
            )
        ),
        "close button got {:?}",
        capture.cursor
    );
}

#[test]
fn floating_window_clips_oversized_children() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("clip_root")
        .layout(UiLayout::column().size(600.0, 400.0).padding(20.0))
        .child(
            UiDocumentNode::new("clip_window")
                .layout(
                    UiLayout::column()
                        .width(240.0)
                        .height(160.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: ignit_ui::UiDimension::Length(10.0),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(10.0),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Clip".into(),
                    open: true,
                })
                .child(
                    UiDocumentNode::new("clip_child")
                        .layout(UiLayout::default().size(900.0, 700.0).shrink(0.0)),
                ),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let window = computed(&world, "clip_window");
    let child = computed(&world, "clip_child");
    assert!(
        child.rect.width > window.rect.width && child.rect.height > window.rect.height,
        "child {}x{} should overflow window {}x{}",
        child.rect.width,
        child.rect.height,
        window.rect.width,
        window.rect.height
    );
    assert!(
        window.clip.is_none(),
        "the window must not clip its own paint"
    );
    let clip = child.clip.expect("window child should be clipped");
    assert_eq!(
        window.rect.intersect(clip),
        Some(clip),
        "child clip {clip:?} should stay inside window {:?}",
        window.rect
    );
}

#[test]
fn floating_window_resize_clamps_to_minimum_size() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("min_root")
        .layout(UiLayout::column().size(600.0, 400.0).padding(20.0))
        .child(
            UiDocumentNode::new("min_window")
                .layout(
                    UiLayout::column()
                        .width(300.0)
                        .height(200.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: ignit_ui::UiDimension::Length(10.0),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(10.0),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Min".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let rect = computed(&world, "min_window");
    let grip = UiPoint::new(
        rect.rect.x + rect.rect.width - 5.0,
        rect.rect.y + rect.rect.height - 5.0,
    );

    world.insert_resource(UiInputState {
        pointer: grip,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(grip.x - 400.0, grip.y - 400.0),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"min_window".into())
        .unwrap();
    let layout = world
        .get_component_store::<UiLayout>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(
        layout.width,
        UiDimension::Length(ignit_ui::MIN_FLOATING_WINDOW_WIDTH)
    );
    assert_eq!(
        layout.height,
        UiDimension::Length(ignit_ui::MIN_FLOATING_WINDOW_HEIGHT)
    );

    update(&mut world, &mut text);
    let rect = computed(&world, "min_window");
    assert_eq!(rect.rect.width, ignit_ui::MIN_FLOATING_WINDOW_WIDTH);
    assert_eq!(rect.rect.height, ignit_ui::MIN_FLOATING_WINDOW_HEIGHT);
}

#[test]
fn floating_window_is_pulled_back_after_viewport_shrink() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("shrink_root")
        .layout(UiLayout::column().width_full().height_full())
        .child(
            UiDocumentNode::new("shrink_window")
                .layout(
                    UiLayout::column()
                        .width(100.0)
                        .height(80.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: UiDimension::Length(1200.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(24.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Shrink".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(1400.0, 900.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    assert_eq!(
        computed(&world, "shrink_window").rect,
        UiRect::new(1200.0, 24.0, 100.0, 80.0)
    );

    set_view_size(&mut world, "shrink_root", 800.0, 600.0);
    update(&mut world, &mut text);

    let window = computed(&world, "shrink_window");
    assert_eq!(window.rect, UiRect::new(700.0, 24.0, 100.0, 80.0));
    assert!(
        window.rect.x >= 0.0 && window.rect.x + window.rect.width <= 800.0,
        "window {:?} should stay inside the 800-wide view",
        window.rect
    );

    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"shrink_window".into())
        .unwrap();
    let layout = world
        .get_component_store::<UiLayout>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(layout.inset.left, UiDimension::Length(700.0));
    assert_eq!(layout.inset.top, UiDimension::Length(24.0));
}

#[test]
fn floating_window_shrinks_to_fit_the_viewport() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("fit_root")
        .layout(UiLayout::column().size(800.0, 600.0))
        .child(
            UiDocumentNode::new("fit_window")
                .layout(
                    UiLayout::column()
                        .width(1200.0)
                        .height(900.0)
                        .absolute()
                        .inset(ignit_ui::UiEdges {
                            left: UiDimension::Length(50.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(50.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Fit".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(800.0, 600.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let window = computed(&world, "fit_window");
    assert_eq!(window.rect, UiRect::new(0.0, 0.0, 800.0, 600.0));

    let entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"fit_window".into())
        .unwrap();
    let layout = world
        .get_component_store::<UiLayout>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    assert_eq!(layout.width, UiDimension::Length(800.0));
    assert_eq!(layout.height, UiDimension::Length(600.0));
    assert_eq!(layout.inset.left, UiDimension::Length(0.0));
    assert_eq!(layout.inset.top, UiDimension::Length(0.0));
}

#[test]
fn wheel_scrolls_a_scroll_container() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("scroll_root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(10.0))
        .child(
            UiDocumentNode::new("scroll_area")
                .layout(UiLayout::default().width(300.0).height(100.0))
                .scroll()
                .child(
                    UiDocumentNode::new("scroll_content")
                        .layout(UiLayout::column().height(300.0).shrink(0.0)),
                ),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let scroll_entity = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"scroll_area".into())
        .unwrap();
    let rect = rect(&world, scroll_entity);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(rect.rect.x + 10.0, rect.rect.y + 10.0),
        wheel: UiPoint::new(0.0, 25.0),
        ..Default::default()
    });
    update(&mut world, &mut text);
    update(&mut world, &mut text);
    let scroll = world
        .get_component_store::<ignit_ui::UiScroll>()
        .unwrap()
        .get_component(scroll_entity.index)
        .copied()
        .unwrap();
    assert!(scroll.offset.y > 0.0);
}

#[test]
fn root_offset_moves_layout_and_hit_testing() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("offset_root")
        .layout(UiLayout::column().size(200.0, 100.0))
        .child(
            UiDocumentNode::new("offset_button")
                .layout(UiLayout::default().size(100.0, 40.0))
                .focusable(),
        );
    root.view = Some(UiView {
        offset: UiPoint::new(300.0, 200.0),
        ..UiView::new(200.0, 100.0)
    });
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let root_rect = computed(&world, "offset_root").rect;
    assert_eq!(root_rect.x, 300.0);
    assert_eq!(root_rect.y, 200.0);
    let button = computed(&world, "offset_button").rect;
    assert_eq!(button.x, 300.0);
    assert_eq!(button.y, 200.0);
    let hit = ignit_ui::hit_test(&world, UiPoint::new(button.x + 5.0, button.y + 5.0)).unwrap();
    assert_eq!(hit.id.as_str(), "offset_button");
    assert!(ignit_ui::hit_test(&world, UiPoint::new(5.0, 5.0)).is_none());
}

#[test]
fn light_theme_draw_text_is_dark() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("light_root")
        .layout(UiLayout::column().size(300.0, 100.0))
        .child(UiDocumentNode::new("light_label").text("Light text"));
    root.view = Some(UiView::new(300.0, 100.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    if let Some(mut themes) = world.get_resource_mut::<UiThemes>() {
        themes.active = UiTheme::light();
    }
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let command = draw
        .commands
        .iter()
        .find(|command| matches!(command, UiDrawCommand::Text { text, .. } if text == "Light text"))
        .unwrap();
    let UiDrawCommand::Text { style, .. } = command else {
        unreachable!()
    };
    assert!(style.color[0] < 0.2, "text color was {:?}", style.color);
}

#[test]
fn switching_theme_updates_text_color() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("switch_root")
        .layout(UiLayout::column().size(300.0, 100.0))
        .child(UiDocumentNode::new("switch_label").text("Switch text"));
    root.view = Some(UiView::new(300.0, 100.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    if let Some(mut themes) = world.get_resource_mut::<UiThemes>() {
        themes.active = UiTheme::light();
    }
    update(&mut world, &mut text);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let command = draw
        .commands
        .iter()
        .find(
            |command| matches!(command, UiDrawCommand::Text { text, .. } if text == "Switch text"),
        )
        .unwrap();
    let UiDrawCommand::Text { style, .. } = command else {
        unreachable!()
    };
    assert!(style.color[0] < 0.2, "text color was {:?}", style.color);
}

#[test]
fn golden_progress_draw_list_signature() {
    let mut world = World::new();
    init(&mut world);
    let _entity = build(
        &mut world,
        "progress_golden",
        UiWidgetSpec::ProgressBar { value: 0.5 },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let signature: Vec<&str> = draw
        .commands
        .iter()
        .map(|command| match command {
            UiDrawCommand::Shadow { .. } => "shadow",
            UiDrawCommand::Rect { .. } => "rect",
            UiDrawCommand::Border { .. } => "border",
            UiDrawCommand::Text { .. } => "text",
            UiDrawCommand::Image { .. } => "image",
            UiDrawCommand::Line { .. } => "line",
        })
        .collect();
    assert_eq!(signature, vec!["rect", "rect"]);
}

#[test]
fn graph_widget_paints_every_series_with_distinct_colours() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "graph",
        UiWidgetSpec::Graph {
            series: vec![
                ignit_ui::UiGraphSeries::new(vec![0.0, 50.0, 100.0], [0.5, 0.9, 0.6, 1.0]),
                ignit_ui::UiGraphSeries::new(vec![100.0, 50.0, 0.0], [1.0, 0.8, 0.4, 1.0]),
            ],
            max: 100.0,
            style: ignit_ui::UiGraphStyle::Bars,
            y_labels: Vec::new(),
            x_labels: Vec::new(),
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    let bars = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: command_entity,
                rect,
                color,
                ..
            } if *command_entity == entity => Some((*rect, *color)),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(bars.len(), 6, "one bar per sample per series");
    assert!(bars.iter().all(|(rect, _)| rect.width >= 1.0));
    assert!(
        bars.iter().any(|(_, color)| *color == [0.5, 0.9, 0.6, 1.0])
            && bars.iter().any(|(_, color)| *color == [1.0, 0.8, 0.4, 1.0]),
        "each series keeps its own colour"
    );
}

#[test]
fn graph_widget_styles_paint_lines_areas_and_scatter_points() {
    let colours = [
        [0.5, 0.9, 0.6, 1.0],
        [1.0, 0.8, 0.4, 1.0],
        [1.0, 0.5, 0.45, 1.0],
    ];

    for style in [ignit_ui::UiGraphStyle::Line, ignit_ui::UiGraphStyle::Area] {
        let mut world = World::new();
        init(&mut world);
        let entity = build(
            &mut world,
            "graph_style",
            UiWidgetSpec::Graph {
                series: vec![ignit_ui::UiGraphSeries::new(
                    vec![0.0, 50.0, 100.0],
                    colours[0],
                )],
                max: 100.0,
                style,
                y_labels: Vec::new(),
                x_labels: Vec::new(),
            },
        );
        let mut text = ignit_ui::UiFallbackTextMeasure;
        update(&mut world, &mut text);

        let draw = world.get_resource::<UiDrawList>().unwrap();
        let rects = draw
            .commands
            .iter()
            .filter_map(|command| match command {
                UiDrawCommand::Rect {
                    entity: command_entity,
                    rect,
                    ..
                } if *command_entity == entity => Some(*rect),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!rects.is_empty());
        assert!(
            rects.iter().all(|rect| rect.width == 1.0),
            "line and area use dense one-pixel columns"
        );
        if style == ignit_ui::UiGraphStyle::Area {
            assert!(rects.len() > 240, "the area adds a fill under the line");
        }
    }

    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "graph_scatter",
        UiWidgetSpec::Graph {
            series: vec![
                ignit_ui::UiGraphSeries::new(vec![0.0, 50.0, 100.0], colours[0])
                    .with_colors(colours.to_vec()),
            ],
            max: 100.0,
            style: ignit_ui::UiGraphStyle::Scatter,
            y_labels: Vec::new(),
            x_labels: Vec::new(),
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    let points = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: command_entity,
                rect,
                color,
                ..
            } if *command_entity == entity => Some((*rect, *color)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(points.len(), 3, "one point per sample");
    assert!(
        points
            .iter()
            .all(|(rect, _)| rect.width == 2.0 && rect.height == 2.0)
    );
    assert_eq!(
        points.iter().map(|(_, color)| *color).collect::<Vec<_>>(),
        colours,
        "scatter uses the per-sample colours"
    );
}

#[test]
fn graph_widget_stacks_series_and_draws_axis_labels() {
    for style in [ignit_ui::UiGraphStyle::Line, ignit_ui::UiGraphStyle::Area] {
        let mut world = World::new();
        init(&mut world);
        let entity = build(
            &mut world,
            "graph_stacked",
            UiWidgetSpec::Graph {
                series: vec![
                    ignit_ui::UiGraphSeries::new(vec![10.0, 20.0, 10.0], [0.5, 0.9, 0.6, 1.0]),
                    ignit_ui::UiGraphSeries::new(vec![5.0, 5.0, 5.0], [1.0, 0.8, 0.4, 1.0]),
                ],
                max: 50.0,
                style,
                y_labels: vec!["0 ms".into(), "25 ms".into(), "50 ms".into()],
                x_labels: vec!["-10s".into(), "-5s".into(), "now".into()],
            },
        );
        let mut text = ignit_ui::UiFallbackTextMeasure;
        update(&mut world, &mut text);

        let draw = world.get_resource::<UiDrawList>().unwrap();
        let rects = draw
            .commands
            .iter()
            .filter(
                |command| matches!(command, UiDrawCommand::Rect { entity: e, .. } if *e == entity),
            )
            .count();
        assert!(rects > 0, "{style:?} paints stacked bands");
        let labels = draw
            .commands
            .iter()
            .filter_map(|command| match command {
                UiDrawCommand::Text {
                    entity: e, text, ..
                } if *e == entity => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(&labels[..3], &["0 ms", "25 ms", "50 ms"]);
        assert_eq!(&labels[3..], &["-10s", "-5s", "now"]);
        if style == ignit_ui::UiGraphStyle::Area {
            assert!(
                draw.commands.iter().any(|command| matches!(
                    command,
                    UiDrawCommand::Rect {
                        entity: e,
                        color,
                        ..
                    } if *e == entity && color[3] < 0.9
                )),
                "area adds translucent stacked fills"
            );
        }
    }
}

#[test]
fn graph_widget_packed_bars_have_no_seams() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "graph_bars",
        UiWidgetSpec::Graph {
            series: vec![ignit_ui::UiGraphSeries::new(
                (0..100).map(|index| index as f32).collect(),
                [0.5, 0.9, 0.6, 1.0],
            )],
            max: 100.0,
            style: ignit_ui::UiGraphStyle::Bars,
            y_labels: Vec::new(),
            x_labels: Vec::new(),
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let bars = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: e, rect, ..
            } if *e == entity => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(bars.len() > 2);
    for pair in bars.windows(2) {
        assert_eq!(
            pair[1].x,
            pair[0].x + pair[0].width,
            "adjacent packed bars touch exactly"
        );
    }
}

#[test]
fn bar_graph_reserves_a_left_gutter_for_axis_labels() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "graph_axis",
        UiWidgetSpec::Graph {
            series: vec![ignit_ui::UiGraphSeries::new(
                (0..60).map(|index| index as f32 % 20.0).collect(),
                [0.5, 0.9, 0.6, 1.0],
            )],
            max: 20.0,
            style: ignit_ui::UiGraphStyle::Bars,
            y_labels: vec!["0 ms".into(), "10 ms".into(), "20 ms".into()],
            x_labels: vec!["-5s".into(), "now".into()],
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    let bar_x = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: e, rect, ..
            } if *e == entity => Some(rect.x),
            _ => None,
        })
        .fold(f32::INFINITY, f32::min);
    let label_right = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Text {
                entity: e,
                rect,
                text,
                ..
            } if *e == entity && text.ends_with("ms") => Some(rect.x + rect.width),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(
        label_right <= bar_x,
        "axis labels stay left of the bars ({label_right} > {bar_x})"
    );
}

#[test]
fn graph_widget_ignores_empty_series() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "graph_empty",
        UiWidgetSpec::Graph {
            series: vec![ignit_ui::UiGraphSeries::default()],
            max: 1.0,
            style: ignit_ui::UiGraphStyle::Bars,
            y_labels: Vec::new(),
            x_labels: Vec::new(),
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    assert!(!draw.commands.iter().any(|command| matches!(
        command,
        UiDrawCommand::Rect {
            entity: command_entity,
            ..
        } if *command_entity == entity
    )));
}

#[test]
fn open_dropdown_paints_an_opaque_popup_above_following_content() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(20.0).gap(8.0))
        .child(
            UiDocumentNode::new("dropdown")
                .layout(UiLayout::default().size(240.0, 38.0))
                .widget(UiWidgetSpec::Dropdown {
                    options: vec!["one".into(), "two".into(), "three".into()],
                    selected: 0,
                    open: false,
                })
                .focusable(),
        )
        .child(
            UiDocumentNode::new("below")
                .layout(UiLayout::default().size(240.0, 80.0))
                .style(UiStyle::default().background(UiColor::rgba([1.0, 0.0, 0.0, 1.0]))),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let dropdown = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"dropdown".into())
        .unwrap();
    let below = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"below".into())
        .unwrap();

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let header = rect(&world, dropdown);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(header.rect.x + 5.0, header.rect.y + 5.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut input = world.get_resource::<UiInputState>().unwrap().clone();
    input.primary_down = false;
    input.primary_pressed = false;
    input.primary_released = true;
    world.insert_resource(input);
    update(&mut world, &mut text);
    update(&mut world, &mut text);

    let open = rect(&world, dropdown);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let popup_background = draw
        .commands
        .iter()
        .enumerate()
        .find_map(|(index, command)| match command {
            UiDrawCommand::Rect {
                entity,
                rect,
                color,
                ..
            } if *entity == dropdown
                && rect.y >= open.rect.y + 38.0
                && rect.height >= 72.0
                && color[3] >= 0.99 =>
            {
                Some(index)
            }
            _ => None,
        })
        .expect("opaque popup background");
    let below_background = draw
        .commands
        .iter()
        .position(|command| {
            matches!(
                command,
                UiDrawCommand::Rect {
                    entity,
                    color,
                    ..
                } if *entity == below && *color == [1.0, 0.0, 0.0, 1.0]
            )
        })
        .expect("following content background");

    assert!(
        popup_background > below_background,
        "the popup paints above later siblings"
    );
}

#[test]
fn open_dropdown_height_matches_its_options() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "dropdown_height",
        UiWidgetSpec::Dropdown {
            options: (0..6).map(|i| format!("Option {i}")).collect(),
            selected: 0,
            open: false,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let start = rect(&world, entity);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(start.rect.x + 5.0, start.rect.y + 5.0),
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut input = world.get_resource::<UiInputState>().unwrap().clone();
    input.primary_down = false;
    input.primary_pressed = false;
    input.primary_released = true;
    world.insert_resource(input);
    update(&mut world, &mut text);
    update(&mut world, &mut text);
    let opened = rect(&world, entity);
    assert_eq!(
        opened.rect.height,
        start.rect.height + 6.0 * 32.0,
        "height {}",
        opened.rect.height
    );
}

#[test]
fn dropdown_extras_draw_thumbnails_and_widen_the_popup_hit_area() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "dropdown_extras",
        UiWidgetSpec::Dropdown {
            options: vec!["(Inherited)".into(), "Textures/albedo.png".into()],
            selected: 0,
            open: false,
        },
    );
    world
        .attach_component(
            &entity,
            ignit_ui::UiDropdownExtras {
                popup_width: Some(360.0),
                images: vec![
                    Some("embed:inherited".into()),
                    Some("asset:Textures/albedo.png".into()),
                ],
                header_labels: Vec::new(),
                show_header_image: true,
            },
        )
        .unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let closed = rect(&world, entity);
    let open_click = UiPoint::new(closed.rect.x + 5.0, closed.rect.y + 5.0);
    world.insert_resource(UiInputState {
        pointer: open_click,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut release = world.get_resource::<UiInputState>().unwrap().clone();
    release.primary_down = false;
    release.primary_pressed = false;
    release.primary_released = true;
    world.insert_resource(release);
    update(&mut world, &mut text);
    update(&mut world, &mut text);

    let open = rect(&world, entity);
    assert!(open.rect.height > closed.rect.height);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    assert!(draw.commands.iter().any(|command| matches!(
        command,
        UiDrawCommand::Image { texture, .. } if texture == "embed:inherited"
    )));
    assert!(draw.commands.iter().any(|command| matches!(
        command,
        UiDrawCommand::Image { texture, .. } if texture == "asset:Textures/albedo.png"
    )));
    drop(draw);

    // The second row extends past the header width thanks to the extras popup
    // width; clicking it must still hit the dropdown and select that option.
    let row_click = UiPoint::new(
        closed.rect.x + closed.rect.width + 60.0,
        closed.rect.y + closed.rect.height + 32.0 + 16.0,
    );
    world.insert_resource(UiInputState {
        pointer: row_click,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut release = world.get_resource::<UiInputState>().unwrap().clone();
    release.pointer = row_click;
    release.primary_down = false;
    release.primary_pressed = false;
    release.primary_released = true;
    world.insert_resource(release);
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(entity.index)
        .cloned()
        .unwrap();
    let UiWidgetSpec::Dropdown { selected, open, .. } = &widget.spec else {
        panic!("expected dropdown");
    };
    assert!(!*open);
    assert_eq!(*selected, 1);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    assert!(draw.commands.iter().any(|command| matches!(
        command,
        UiDrawCommand::Image { texture, .. } if texture == "asset:Textures/albedo.png"
    )));
}

#[test]
fn open_dropdown_escapes_a_narrow_scroll_viewport_horizontally() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("scroll_popup_root")
        .layout(UiLayout::column().size(500.0, 300.0).padding(20.0).gap(8.0))
        .child(
            UiDocumentNode::new("narrow_scroll")
                .layout(UiLayout::column().size(180.0, 200.0))
                .scroll()
                .child(
                    UiDocumentNode::new("wide_dropdown")
                        .layout(UiLayout::default().size(160.0, 32.0))
                        .widget(UiWidgetSpec::Dropdown {
                            options: vec![
                                "First".into(),
                                "Textures/very_long_texture_name.png".into(),
                            ],
                            selected: 0,
                            open: false,
                        })
                        .focusable(),
                ),
        );
    root.view = Some(UiView::new(500.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let dropdown = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"wide_dropdown".into())
        .unwrap();
    world
        .attach_component(
            &dropdown,
            ignit_ui::UiDropdownExtras {
                popup_width: Some(380.0),
                images: vec![None, None],
                header_labels: vec![None, None],
                show_header_image: false,
            },
        )
        .unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let closed = rect(&world, dropdown);
    let open_click = UiPoint::new(closed.rect.x + 5.0, closed.rect.y + 5.0);
    world.insert_resource(UiInputState {
        pointer: open_click,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut release = world.get_resource::<UiInputState>().unwrap().clone();
    release.primary_down = false;
    release.primary_pressed = false;
    release.primary_released = true;
    world.insert_resource(release);
    update(&mut world, &mut text);
    update(&mut world, &mut text);
    let open = rect(&world, dropdown);
    let clip = open.clip.expect("open dropdown clip");
    assert!(
        clip.x + clip.width >= 400.0,
        "popup clip should reach across the root view, got {clip:?}"
    );

    let row_click = UiPoint::new(
        closed.rect.x + 300.0,
        closed.rect.y + closed.rect.height + 16.0 + 32.0,
    );
    world.insert_resource(UiInputState {
        pointer: row_click,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut release = world.get_resource::<UiInputState>().unwrap().clone();
    release.pointer = row_click;
    release.primary_down = false;
    release.primary_pressed = false;
    release.primary_released = true;
    world.insert_resource(release);
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .unwrap()
        .get_component(dropdown.index)
        .cloned()
        .unwrap();
    let UiWidgetSpec::Dropdown { selected, .. } = &widget.spec else {
        panic!("expected dropdown");
    };
    assert_eq!(*selected, 1);
}

#[test]
fn tabs_in_scroll_content_draw_their_labels() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("scroll_root")
        .layout(UiLayout::column().size(400.0, 300.0).padding(16.0).gap(8.0))
        .scroll()
        .child(UiDocumentNode::new("spacer").layout(UiLayout::default().height(120.0)))
        .child(
            UiDocumentNode::new("tabs")
                .layout(UiLayout::default().width(360.0).height(44.0))
                .widget(UiWidgetSpec::Tabs {
                    tabs: vec!["Overview".into(), "Rendering".into(), "Console".into()],
                    active: 0,
                    contents: Vec::new(),
                }),
        );
    root.view = Some(UiView::new(400.0, 300.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let tabs = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"tabs".into())
        .unwrap();
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    let labels = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Text { entity, text, .. } if *entity == tabs => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["Overview", "Rendering", "Console"]);
}

#[test]
fn a_locked_docked_window_can_still_be_dragged_out() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("dock_host")
        .layout(UiLayout::column().size(600.0, 400.0))
        .child(
            UiDocumentNode::new("dock_panel")
                .layout(
                    UiLayout::column()
                        .size(300.0, 200.0)
                        .absolute()
                        .inset(UiEdges {
                            left: UiDimension::Length(10.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(10.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Docked".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut dock = ignit_ui::UiDockState::default();
    dock.enabled = true;
    dock.host = Some("dock_host".into());
    dock.layout = ignit_ui::UiDockLayout::new(ignit_ui::UiDockNode::split_with(
        ignit_ui::UiDockAxis::Horizontal,
        0.5,
        ignit_ui::UiDockNode::leaf("dock_panel"),
        ignit_ui::UiDockNode::viewport(),
    ));
    world.insert_resource(dock);

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let panel: ignit_ui::UiId = "dock_panel".into();
    assert!(
        world
            .get_resource::<ignit_ui::UiDockState>()
            .unwrap()
            .layout
            .contains(&panel),
        "the panel should start docked"
    );
    if let Some(mut dock) = world.get_resource_mut::<ignit_ui::UiDockState>() {
        dock.layout.set_locked(panel.clone(), true);
    }

    let docked = computed(&world, "dock_panel").rect;
    let title = UiPoint::new(docked.x + 40.0, docked.y + 10.0);

    // A pinned window still starts a dock drag from its title bar, so it can
    // be pulled out of the layout.
    world.insert_resource(UiInputState {
        pointer: title,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(5000.0, 5000.0),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(5000.0, 5000.0),
        primary_released: true,
        ..Default::default()
    });
    update(&mut world, &mut text);

    let dock = world.get_resource::<ignit_ui::UiDockState>().unwrap();
    assert!(
        !dock.layout.contains(&panel),
        "a pinned docked window must undock when it is dragged out"
    );
    assert!(dock.layout.is_locked(&panel));
}

#[test]
fn dock_tabs_show_close_buttons_for_the_active_and_hovered_tab() {
    fn window(id: &str, title: &str) -> UiDocumentNode {
        UiDocumentNode::new(id)
            .layout(
                UiLayout::column()
                    .size(300.0, 200.0)
                    .absolute()
                    .inset(UiEdges {
                        left: UiDimension::Length(10.0),
                        right: UiDimension::Auto,
                        top: UiDimension::Length(10.0),
                        bottom: UiDimension::Auto,
                    }),
            )
            .widget(UiWidgetSpec::FloatingWindow {
                title: title.into(),
                open: true,
            })
    }

    fn close_count(world: &World, entity: Entity) -> usize {
        let draw = world.get_resource::<UiDrawList>().unwrap();
        draw.commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    UiDrawCommand::Text {
                        entity: command_entity,
                        text,
                        ..
                    } if *command_entity == entity && text.as_str() == "×"
                )
            })
            .count()
    }

    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("dock_host")
        .layout(UiLayout::column().size(600.0, 400.0))
        .child(window("win_a", "A"))
        .child(window("win_b", "B"));
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut dock = UiDockState::default();
    dock.enabled = true;
    dock.host = Some("dock_host".into());
    dock.layout = UiDockLayout::new(UiDockNode::tabs(["win_a", "win_b"]));
    world.insert_resource(dock);

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let strip = world
        .get_resource::<UiForest>()
        .unwrap()
        .find(&"__dock_tabs:root".into())
        .expect("tab strip");
    assert_eq!(close_count(&world, strip), 1, "only the active tab");

    world.insert_resource(UiInputState {
        pointer: UiPoint::new(450.0, 15.0),
        ..Default::default()
    });
    update(&mut world, &mut text);
    assert_eq!(close_count(&world, strip), 2, "hovered tab adds its close");
}

#[test]
fn a_single_docked_window_draws_a_title_close_button() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("dock_host")
        .layout(UiLayout::column().size(600.0, 400.0))
        .child(
            UiDocumentNode::new("solo")
                .layout(UiLayout::column().size(300.0, 200.0))
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Solo".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut dock = UiDockState::default();
    dock.enabled = true;
    dock.host = Some("dock_host".into());
    dock.layout = UiDockLayout::new(UiDockNode::leaf("solo"));
    world.insert_resource(dock);

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let window = world
        .get_resource::<UiForest>()
        .unwrap()
        .find(&"solo".into())
        .expect("window");
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let closes = draw
        .commands
        .iter()
        .filter(|command| {
            matches!(
                command,
                UiDrawCommand::Text {
                    entity,
                    text,
                    ..
                } if *entity == window && text.as_str() == "×"
            )
        })
        .count();
    assert_eq!(closes, 1);
}

#[test]
fn clicking_the_dock_lock_pins_a_floating_window() {
    let mut world = World::new();
    init(&mut world);
    let mut root = UiDocumentNode::new("dock_host")
        .layout(UiLayout::column().size(600.0, 400.0))
        .child(
            UiDocumentNode::new("dock_window")
                .layout(
                    UiLayout::column()
                        .size(300.0, 200.0)
                        .absolute()
                        .inset(UiEdges {
                            left: UiDimension::Length(20.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(20.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .widget(UiWidgetSpec::FloatingWindow {
                    title: "Pinned".into(),
                    open: true,
                }),
        );
    root.view = Some(UiView::new(600.0, 400.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();

    let mut dock = ignit_ui::UiDockState::default();
    dock.enabled = true;
    dock.host = Some("dock_host".into());
    world.insert_resource(dock);

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let before = computed(&world, "dock_window").rect;
    let lock = ignit_ui::dock::dock_lock_rect(before);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    assert!(
        draw.commands
            .iter()
            .any(|command| matches!(command, UiDrawCommand::Border { rect, .. } if *rect == lock)),
        "the dock lock chip should be painted"
    );
    drop(draw);

    let point = UiPoint::new(lock.x + lock.width * 0.5, lock.y + lock.height * 0.5);

    // The press pins the window instead of starting a title-bar drag.
    world.insert_resource(UiInputState {
        pointer: point,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    assert!(
        world
            .get_resource::<ignit_ui::UiDockState>()
            .unwrap()
            .layout
            .is_locked(&"dock_window".into())
    );

    // Moving with the button still down must not move the window.
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(point.x - 80.0, point.y + 60.0),
        primary_down: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        pointer: UiPoint::new(point.x - 80.0, point.y + 60.0),
        primary_released: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    assert_eq!(computed(&world, "dock_window").rect, before);

    // A second click on the same chip releases the window again.
    world.insert_resource(UiInputState {
        pointer: point,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    assert!(
        !world
            .get_resource::<ignit_ui::UiDockState>()
            .unwrap()
            .layout
            .is_locked(&"dock_window".into())
    );
}

#[test]
fn dropdown_flips_up_and_scrolls_when_space_runs_out() {
    let mut world = World::new();
    init(&mut world);
    let options = (0..10).map(|index| format!("option {index}")).collect();
    let mut root = UiDocumentNode::new("flip_root")
        .layout(UiLayout::column().size(400.0, 200.0).padding(20.0).gap(8.0))
        .child(UiDocumentNode::new("spacer").layout(UiLayout::default().height(100.0)))
        .child(
            UiDocumentNode::new("flip_dropdown")
                .layout(UiLayout::default().size(240.0, 38.0))
                .widget(UiWidgetSpec::Dropdown {
                    options,
                    selected: 0,
                    open: false,
                })
                .focusable(),
        );
    root.view = Some(UiView::new(400.0, 200.0));
    UiBuilder::new().root(root).build(&mut world).unwrap();
    let dropdown = world
        .get_resource::<ignit_ui::UiForest>()
        .unwrap()
        .find(&"flip_dropdown".into())
        .unwrap();

    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    let closed = rect(&world, dropdown);

    // Open the dropdown with a click on its header.
    let pointer = UiPoint::new(closed.rect.x + 5.0, closed.rect.y + 5.0);
    world.insert_resource(UiInputState {
        pointer,
        primary_down: true,
        primary_pressed: true,
        ..Default::default()
    });
    update(&mut world, &mut text);
    let mut input = world.get_resource::<UiInputState>().unwrap().clone();
    input.primary_down = false;
    input.primary_pressed = false;
    input.primary_released = true;
    world.insert_resource(input);
    update(&mut world, &mut text);
    update(&mut world, &mut text);

    let widget = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(dropdown.index).cloned())
        .expect("dropdown widget");
    assert!(widget.dropdown_up, "the list must flip above the header");
    assert_eq!(widget.dropdown_visible, 3);
    let open = rect(&world, dropdown);
    assert!(open.rect.y < closed.rect.y, "the node shifted upward");
    assert!(open.rect.y >= 0.0);
    assert!(open.rect.y + open.rect.height <= 200.0);

    // The wheel scrolls the open list instead of the surrounding view.
    world.insert_resource(UiInputState {
        pointer,
        wheel: UiPoint::new(0.0, 24.0),
        ..Default::default()
    });
    update(&mut world, &mut text);
    let widget = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(dropdown.index).cloned())
        .expect("dropdown widget");
    assert_eq!(widget.dropdown_scroll, 1);
    assert_eq!(rect(&world, dropdown).rect.y, open.rect.y);
}

#[test]
fn waveform_widget_paints_min_max_buckets_around_the_center() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "waveform",
        UiWidgetSpec::Waveform {
            minimums: vec![-0.5, 0.25, 0.0],
            maximums: vec![0.5, 0.75, 0.0],
            range: 1.0,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let draw = world.get_resource::<UiDrawList>().unwrap();
    let lines = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Line {
                entity: command_entity,
                rect,
                ..
            } if *command_entity == entity => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 1, "the center baseline is painted");
    let bars = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: command_entity,
                rect,
                ..
            } if *command_entity == entity => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bars.len(), 2, "a silent bucket draws no bar");
    let center = lines[0].y;
    assert!(bars.iter().all(|rect| rect.height > 0.0));
    assert!(bars[0].y < center && bars[0].y + bars[0].height > center);
    assert!(
        bars[1].y + bars[1].height < center,
        "the second bucket is positive only"
    );
}

#[test]
fn heatmap_widget_merges_horizontal_runs_of_the_same_shade() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "heatmap",
        UiWidgetSpec::Heatmap {
            columns: 2,
            rows: 2,
            values: vec![1.0, 1.0, 0.0, 0.0],
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);

    let computed = rect(&world, entity);
    let draw = world.get_resource::<UiDrawList>().unwrap();
    let cells = draw
        .commands
        .iter()
        .filter_map(|command| match command {
            UiDrawCommand::Rect {
                entity: command_entity,
                rect,
                color,
                ..
            } if *command_entity == entity => Some((*rect, *color)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), 2, "each uniform row merges into one rect");
    assert_eq!(cells[0].0.width, computed.content.width);
    assert_eq!(cells[1].0.width, computed.content.width);
    assert_ne!(cells[0].1, cells[1].1);
    assert!(cells[0].0.y < cells[1].0.y);
}

#[test]
fn read_only_text_box_allows_select_all_and_copy_but_not_edits() {
    let mut world = World::new();
    init(&mut world);
    let entity = build(
        &mut world,
        "log",
        UiWidgetSpec::TextBox {
            value: "first line\nsecond line".into(),
            placeholder: String::new(),
            multiline: true,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: true,
        },
    );
    let mut text = ignit_ui::UiFallbackTextMeasure;
    update(&mut world, &mut text);
    ignit_ui::focus_entity(&mut world, entity);
    world.insert_resource(UiInputState {
        text: "edited".into(),
        ..Default::default()
    });
    update(&mut world, &mut text);
    let value = world
        .get_component_store::<UiText>()
        .unwrap()
        .get_component(entity.index)
        .unwrap()
        .value
        .clone();
    assert_eq!(value, "first line\nsecond line");

    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Character('a')],
        modifiers: ignit_ui::UiModifiers {
            ctrl: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    world.insert_resource(UiInputState {
        keys_pressed: vec![ignit_ui::UiKey::Character('c')],
        modifiers: ignit_ui::UiModifiers {
            ctrl: true,
            ..Default::default()
        },
        ..Default::default()
    });
    update(&mut world, &mut text);
    let clipboard = world.get_resource::<UiClipboardResource>().unwrap();
    assert_eq!(
        clipboard.get_text().as_deref(),
        Some("first line\nsecond line")
    );
}
