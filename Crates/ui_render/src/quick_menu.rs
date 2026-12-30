//! Generic searchable quick-settings overlay.
//!
//! The menu is built from [`QuickMenuRegistry`] entries, opened with the
//! physical Backquote key or the controller `L1+R1` chord, and supports mouse,
//! keyboard, and controller navigation. While open it owns gameplay input.

use std::collections::HashMap;

use ignit_ecs::World;
use ignit_ecs_bridge::{
    CursorGrabState, DeltaTime, EngineEvent, EngineEvents, UiGamepadInput, WindowScaleFactor,
    WindowSize,
};
use ignit_ui::{
    QuickMenuRegistry, QuickMenuState, QuickSettingChange, QuickSettingValue, UiAlign, UiBorder,
    UiBuilder, UiColor, UiDimension, UiDirty, UiDocumentNode, UiEdges, UiHandle, UiId,
    UiInputState, UiJustify, UiKey, UiLayout, UiPoint, UiRect, UiSize, UiStyle, UiText,
    UiTextStyle, UiTextWrap, UiView, UiWidget, UiWidgetSpec, filtered_indices,
};

/// Root paint order high enough to cover editor floating windows.
const QUICK_MENU_ORDER: i32 = 100_000;
const ROOT_ID: &str = "__quick_menu_root";
const PANEL_ID: &str = "__quick_menu_panel";
const TITLE_ID: &str = "__quick_menu_title";
const SEARCH_ID: &str = "__quick_menu_search";
const SCROLL_ID: &str = "__quick_menu_scroll";
const EMPTY_ID: &str = "__quick_menu_empty";
const FOOTER_ID: &str = "__quick_menu_footer";
const FOOTER_KEYBOARD_ID: &str = "__quick_menu_footer_keyboard";
const FOOTER_CONTROLLER_ID: &str = "__quick_menu_footer_controller";
const KEYBOARD_HINT: &str = "Keyboard: type to search  ·  Up/Down select  ·  Enter toggle  ·  Left/Right change  ·  Esc close";
const CONTROLLER_HINT: &str =
    "Controller: D-pad select  ·  A toggle  ·  Left/Right change  ·  L1+R1 or B/Start close";
const ROW_HEIGHT: f32 = 30.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 2.0;
const STICK_THRESHOLD: f32 = 0.55;
const CHOICE_WIDTH: f32 = 280.0;
const PANEL_MAX_WIDTH: f32 = 620.0;
const PANEL_MAX_HEIGHT: f32 = 520.0;
const PANEL_MARGIN: f32 = 24.0;
const FALLBACK_VIEW: (f32, f32) = (1280.0, 720.0);

#[derive(Clone, Debug)]
struct RowUi {
    setting_index: usize,
    section: &'static str,
    handle: UiHandle,
    control: UiHandle,
    header: Option<UiHandle>,
}

#[derive(Clone, Debug)]
struct BuiltQuickMenu {
    root: UiHandle,
    panel: UiHandle,
    search: UiHandle,
    scroll: UiHandle,
    empty: Option<UiHandle>,
    rows: Vec<RowUi>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Repeat {
    was_down: bool,
    elapsed: f32,
    fired: bool,
}

impl Repeat {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn pulse(&mut self, down: bool, dt: f32) -> bool {
        if !down {
            self.reset();
            return false;
        }
        if !self.was_down {
            self.was_down = true;
            self.elapsed = 0.0;
            self.fired = false;
            return true;
        }
        self.elapsed += dt;
        if !self.fired && self.elapsed >= 0.35 {
            self.fired = true;
            self.elapsed = 0.0;
            return true;
        }
        if self.fired && self.elapsed >= 0.12 {
            self.elapsed = 0.0;
            return true;
        }
        false
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct QuickMenuUi {
    built: bool,
    built_ids: Vec<&'static str>,
    root: Option<UiHandle>,
    panel: Option<UiHandle>,
    search: Option<UiHandle>,
    scroll: Option<UiHandle>,
    empty: Option<UiHandle>,
    rows: Vec<RowUi>,
    previous_backquote: bool,
    previous_chord: bool,
    previous_east: bool,
    previous_south: bool,
    previous_start: bool,
    up: Repeat,
    down: Repeat,
    left: Repeat,
    right: Repeat,
    last_open: bool,
    last_selected: usize,
    last_query: String,
    saved_cursor_grab: Option<bool>,
}

/// Creates the quick-menu state resource if needed.
pub(crate) fn init(world: &mut World) {
    ignit_ui::init(world);
    if world.get_resource::<QuickMenuUi>().is_none() {
        world.insert_resource(QuickMenuUi::default());
    }
}

fn text_style(size: f32, color: UiColor, weight: u16) -> UiTextStyle {
    UiTextStyle {
        size,
        color,
        weight,
        wrap: UiTextWrap::NoWrap,
        ellipsis: true,
        ..Default::default()
    }
}

fn row_style(selected: bool) -> UiStyle {
    UiStyle {
        background: selected.then(|| UiColor::rgba([0.28, 0.55, 0.86, 0.30])),
        radius: ignit_ui::UiCorners::all(5.0),
        cursor: Some(ignit_ui::UiCursorIcon::Pointer),
        ..Default::default()
    }
}

fn section_style() -> UiStyle {
    UiStyle {
        text: Some(text_style(12.0, UiColor::token("text_muted"), 600)),
        ..Default::default()
    }
}

fn label_style() -> UiStyle {
    UiStyle {
        text: Some(text_style(13.0, UiColor::token("text"), 400)),
        ..Default::default()
    }
}

fn control_style() -> UiStyle {
    UiStyle {
        text: Some(text_style(11.0, UiColor::token("text"), 400)),
        ..Default::default()
    }
}

fn logical_view(world: &World) -> (f32, f32, f32) {
    let scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.01);
    let (width, height) = world
        .get_resource::<WindowSize>()
        .map(|size| (size.0.x as f32, size.0.y as f32))
        .unwrap_or((0.0, 0.0));
    if width <= 0.0 || height <= 0.0 {
        (FALLBACK_VIEW.0, FALLBACK_VIEW.1, 1.0)
    } else {
        (width / scale, height / scale, scale)
    }
}

fn panel_layout(world: &World) -> UiLayout {
    let (view_width, view_height, _) = logical_view(world);
    let width = (view_width - PANEL_MARGIN * 2.0).clamp(360.0, PANEL_MAX_WIDTH);
    let height = (view_height - PANEL_MARGIN * 2.0).clamp(240.0, PANEL_MAX_HEIGHT);
    UiLayout::column()
        .width(width)
        .height(height)
        .padding(14.0)
        .gap(8.0)
        .shrink(0.0)
}

fn build_ui(world: &mut World) -> Option<BuiltQuickMenu> {
    let entries: Vec<(usize, &'static str, &'static str, Option<QuickSettingValue>)> = {
        let registry = world.get_resource::<QuickMenuRegistry>()?;
        if registry.settings().is_empty() {
            return None;
        }
        registry
            .settings()
            .iter()
            .enumerate()
            .map(|(index, setting)| {
                (
                    index,
                    setting.section(),
                    setting.label(),
                    setting.value(world),
                )
            })
            .collect()
    };

    let mut rows_doc = Vec::new();
    let mut row_specs: Vec<(usize, &'static str, String, String, Option<String>)> = Vec::new();
    let mut previous_section = None;
    for (index, section, label, _) in entries {
        let header_id = if previous_section != Some(section) {
            let header_id = format!("__quick_menu_section_{index}");
            let header = UiDocumentNode::new(header_id.clone())
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(HEADER_HEIGHT)
                        .padding_edges(UiEdges {
                            left: ignit_ui::UiLengthPercentage::Length(8.0),
                            right: ignit_ui::UiLengthPercentage::Length(8.0),
                            top: ignit_ui::UiLengthPercentage::Zero,
                            bottom: ignit_ui::UiLengthPercentage::Zero,
                        })
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .text(section)
                .style(section_style().visible(false));
            rows_doc.push(header);
            previous_section = Some(section);
            Some(header_id)
        } else {
            None
        };
        let row_id = format!("__quick_menu_row_{index}");
        let label_id = format!("__quick_menu_label_{index}");
        let control_id = format!("__quick_menu_control_{index}");
        let row = UiDocumentNode::new(row_id.clone())
            .layout(
                UiLayout::row()
                    .width_full()
                    .height(ROW_HEIGHT)
                    .padding_edges(UiEdges {
                        left: ignit_ui::UiLengthPercentage::Length(8.0),
                        right: ignit_ui::UiLengthPercentage::Length(8.0),
                        top: ignit_ui::UiLengthPercentage::Zero,
                        bottom: ignit_ui::UiLengthPercentage::Zero,
                    })
                    .gap(8.0)
                    .align_items(UiAlign::Center)
                    .shrink(0.0),
            )
            .style(row_style(false).visible(false))
            .child(
                UiDocumentNode::new(label_id)
                    .layout(
                        UiLayout::row()
                            .grow()
                            .shrink(1.0)
                            .height_full()
                            .align_items(UiAlign::Center),
                    )
                    .text(label)
                    .style(label_style()),
            )
            .child(
                UiDocumentNode::new(control_id.clone())
                    .layout(UiLayout::default().size(40.0, 22.0).shrink(0.0))
                    .widget(UiWidgetSpec::Toggle { on: false })
                    .style(control_style()),
            );
        rows_doc.push(row);
        row_specs.push((index, section, row_id, control_id, header_id));
    }

    let search = UiDocumentNode::new(SEARCH_ID)
        .layout(
            UiLayout::row()
                .width_full()
                .height(36.0)
                .padding(8.0)
                .align_items(UiAlign::Center)
                .shrink(0.0),
        )
        .text("Search settings...")
        .style(UiStyle {
            background: Some(UiColor::token("bg")),
            border: Some(UiBorder {
                width: 1.0,
                color: UiColor::token("border"),
            }),
            radius: ignit_ui::UiCorners::all(6.0),
            text: Some(text_style(14.0, UiColor::token("text"), 400)),
            ..Default::default()
        });

    let footer = UiDocumentNode::new(FOOTER_ID)
        .layout(
            UiLayout::column()
                .width_full()
                .height(34.0)
                .gap(2.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(FOOTER_KEYBOARD_ID)
                .layout(UiLayout::row().width_full().height(15.0).shrink(0.0))
                .text(KEYBOARD_HINT)
                .style(UiStyle {
                    text: Some(text_style(11.0, UiColor::token("text_muted"), 400)),
                    ..Default::default()
                }),
        )
        .child(
            UiDocumentNode::new(FOOTER_CONTROLLER_ID)
                .layout(UiLayout::row().width_full().height(15.0).shrink(0.0))
                .text(CONTROLLER_HINT)
                .style(UiStyle {
                    text: Some(text_style(11.0, UiColor::token("text_muted"), 400)),
                    ..Default::default()
                }),
        );

    let mut scroll_layout = UiLayout::column()
        .width_full()
        .grow()
        .gap(ROW_GAP)
        .shrink(1.0);
    scroll_layout.min_height = UiDimension::Length(0.0);
    scroll_layout.min_width = UiDimension::Length(0.0);
    scroll_layout.flex_basis = UiDimension::Length(0.0);
    let mut scroll = UiDocumentNode::new(SCROLL_ID)
        .layout(scroll_layout)
        .scroll();
    for row in rows_doc {
        scroll = scroll.child(row);
    }
    scroll = scroll.child(
        UiDocumentNode::new(EMPTY_ID)
            .layout(
                UiLayout::row()
                    .width_full()
                    .height(ROW_HEIGHT)
                    .padding_edges(UiEdges {
                        left: ignit_ui::UiLengthPercentage::Length(8.0),
                        right: ignit_ui::UiLengthPercentage::Length(8.0),
                        top: ignit_ui::UiLengthPercentage::Zero,
                        bottom: ignit_ui::UiLengthPercentage::Zero,
                    })
                    .align_items(UiAlign::Center)
                    .shrink(0.0),
            )
            .text("No settings match your search.")
            .style(
                UiStyle::default()
                    .padding_text(text_style(13.0, UiColor::token("text_muted"), 400))
                    .visible(false),
            ),
    );

    let panel = UiDocumentNode::new(PANEL_ID)
        .layout(panel_layout(world))
        .style(UiStyle {
            background: Some(UiColor::token("surface")),
            border: Some(UiBorder {
                width: 1.0,
                color: UiColor::token("border"),
            }),
            radius: ignit_ui::UiCorners::all(8.0),
            shadow: Some(ignit_ui::UiShadow::default()),
            ..Default::default()
        })
        .child(
            UiDocumentNode::new(TITLE_ID)
                .layout(UiLayout::row().width_full().height(26.0).shrink(0.0))
                .text("Quick Settings")
                .style(UiStyle {
                    text: Some(text_style(18.0, UiColor::token("text"), 600)),
                    ..Default::default()
                }),
        )
        .child(search)
        .child(scroll)
        .child(footer);

    let (view_width, view_height, scale) = logical_view(world);
    let mut root = UiDocumentNode::new(ROOT_ID)
        .layout(
            UiLayout::column()
                .width_full()
                .height_full()
                .align_items(UiAlign::Center)
                .justify(UiJustify::Center),
        )
        .widget(UiWidgetSpec::Modal { open: false })
        .style(UiStyle::default().visible(false))
        .child(panel);
    root.view = Some(UiView {
        size: UiSize::new(view_width, view_height),
        scale,
        order: QUICK_MENU_ORDER,
        ..Default::default()
    });
    let root = UiBuilder::new()
        .root(root)
        .build(world)
        .ok()?
        .into_iter()
        .next()?;
    let panel = UiHandle::find(world, &UiId::from(PANEL_ID))?;
    let search = UiHandle::find(world, &UiId::from(SEARCH_ID))?;
    let scroll = UiHandle::find(world, &UiId::from(SCROLL_ID))?;
    let empty = UiHandle::find(world, &UiId::from(EMPTY_ID));

    let mut rows = Vec::with_capacity(row_specs.len());
    for (setting_index, section, row_id, control_id, header_id) in row_specs {
        let handle = UiHandle::find(world, &UiId::from(row_id.as_str()))?;
        let control = UiHandle::find(world, &UiId::from(control_id.as_str()))?;
        let header = header_id.and_then(|id| UiHandle::find(world, &UiId::from(id.as_str())));
        rows.push(RowUi {
            setting_index,
            section,
            handle,
            control,
            header,
        });
    }

    Some(BuiltQuickMenu {
        root,
        panel,
        search,
        scroll,
        empty,
        rows,
    })
}

fn ensure_built(world: &mut World, ui: &mut QuickMenuUi) -> bool {
    let ids: Vec<&'static str> = world
        .get_resource::<QuickMenuRegistry>()
        .map(|registry| {
            registry
                .settings()
                .iter()
                .map(|setting| setting.id())
                .collect()
        })
        .unwrap_or_default();
    if ui.built && ui.built_ids == ids {
        return true;
    }
    if let Some(root) = ui.root.take()
        && UiHandle::find(world, &root.id).is_some()
    {
        ignit_ui::despawn_subtree(world, root.entity);
    }
    ui.built = false;
    ui.panel = None;
    ui.search = None;
    ui.scroll = None;
    ui.empty = None;
    ui.rows.clear();
    ui.built_ids.clear();
    if ids.is_empty() {
        return false;
    }
    let Some(built) = build_ui(world) else {
        return false;
    };
    ui.built = true;
    ui.built_ids = ids;
    ui.root = Some(built.root);
    ui.panel = Some(built.panel);
    ui.search = Some(built.search);
    ui.scroll = Some(built.scroll);
    ui.empty = built.empty;
    ui.rows = built.rows;
    true
}

fn sync_layout(world: &mut World, ui: &QuickMenuUi) {
    let (view_width, view_height, scale) = logical_view(world);
    if let Some(root) = ui.root.as_ref() {
        let current = world
            .get_component_store::<UiView>()
            .and_then(|store| store.get_component(root.entity.index).copied());
        let differs = current.is_none_or(|view| {
            (view.size.width - view_width).abs() > 0.5
                || (view.size.height - view_height).abs() > 0.5
                || (view.scale - scale).abs() > 0.001
                || view.order != QUICK_MENU_ORDER
        });
        if differs {
            let mut view = current.unwrap_or_else(|| UiView::new(view_width, view_height));
            view.size = UiSize::new(view_width, view_height);
            view.scale = scale;
            view.order = QUICK_MENU_ORDER;
            root.set_view(world, view);
        }
    }
    if let Some(panel) = ui.panel.as_ref() {
        let layout = panel_layout(world);
        let current = world
            .get_component_store::<UiLayout>()
            .and_then(|store| store.get_component(panel.entity.index).cloned());
        if current.as_ref() != Some(&layout) {
            panel.set_layout(world, layout);
        }
    }
}

fn set_visible(handle: &UiHandle, world: &mut World, visible: bool) {
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(handle.entity.index).cloned())
        .and_then(|style| style.visible);
    if current != Some(visible) {
        handle.set_visible(world, visible);
    }
}

fn set_text(handle: &UiHandle, world: &mut World, text: &str) {
    let current = world.get_component_store::<UiText>().and_then(|store| {
        store
            .get_component(handle.entity.index)
            .map(|text| text.value.clone())
    });
    if current.as_deref() != Some(text) {
        handle.set_text(world, text);
    }
}

fn set_style(handle: &UiHandle, world: &mut World, style: UiStyle) {
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(handle.entity.index).cloned());
    if current.as_ref() != Some(&style) {
        handle.set_style(world, style);
    }
}

fn mark_dirty(world: &mut World, entity: ignit_ecs::Entity, dirty: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | dirty;
        store.attach(entity.index, next);
    }
}

fn set_control_layout(handle: &UiHandle, world: &mut World, layout: UiLayout) {
    let current = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(handle.entity.index).cloned());
    if current.as_ref() != Some(&layout) {
        handle.set_layout(world, layout);
    }
}

fn update_row_control(world: &mut World, row: &RowUi, value: Option<&QuickSettingValue>) {
    let control = &row.control;
    let mut paint_changed = false;
    match value {
        Some(QuickSettingValue::Toggle(on)) => {
            set_control_layout(
                control,
                world,
                UiLayout::default().size(40.0, 22.0).shrink(0.0),
            );
            if let Some(store) = world.get_component_store_mut::<UiWidget>()
                && let Some(widget) = store
                    .get_mut_store()
                    .get_component_mut(control.entity.index)
            {
                match &mut widget.spec {
                    UiWidgetSpec::Toggle { on: current } => {
                        if *current != *on {
                            *current = *on;
                            paint_changed = true;
                        }
                    }
                    _ => {
                        widget.spec = UiWidgetSpec::Toggle { on: *on };
                        paint_changed = true;
                    }
                }
            }
        }
        Some(QuickSettingValue::Choice { selected, labels }) => {
            set_control_layout(
                control,
                world,
                UiLayout::row().width(CHOICE_WIDTH).height(22.0).shrink(0.0),
            );
            if let Some(store) = world.get_component_store_mut::<UiWidget>()
                && let Some(widget) = store
                    .get_mut_store()
                    .get_component_mut(control.entity.index)
            {
                let same_options = match &mut widget.spec {
                    UiWidgetSpec::RadioGroup {
                        options,
                        selected: current,
                        horizontal,
                    } => {
                        if *current != *selected {
                            *current = *selected;
                            paint_changed = true;
                        }
                        if !*horizontal {
                            *horizontal = true;
                            paint_changed = true;
                        }
                        options.len() == labels.len()
                            && options.iter().zip(labels.iter()).all(|(a, b)| a == b)
                    }
                    _ => false,
                };
                if !same_options {
                    widget.spec = UiWidgetSpec::RadioGroup {
                        options: labels.iter().map(|label| (*label).to_string()).collect(),
                        selected: *selected,
                        horizontal: true,
                    };
                    paint_changed = true;
                }
            }
        }
        None => {}
    }
    if paint_changed {
        mark_dirty(world, control.entity, UiDirty::PAINT);
    }
}

fn current_indices(world: &World, query: &str) -> Vec<usize> {
    let Some(registry) = world.get_resource::<QuickMenuRegistry>() else {
        return Vec::new();
    };
    filtered_indices(&registry, world, query)
}

fn apply_setting(
    world: &mut World,
    indices: &[usize],
    selected: usize,
    change: QuickSettingChange,
) {
    let Some(&setting_index) = indices.get(selected) else {
        return;
    };
    let setting = world
        .get_resource::<QuickMenuRegistry>()
        .and_then(|registry| registry.setting(setting_index));
    if let Some(setting) = setting {
        setting.apply(world, change);
    }
}

fn row_rect(world: &World, handle: &UiHandle) -> Option<UiRect> {
    world
        .get_component_store::<ignit_ui::UiComputed>()
        .and_then(|store| {
            store
                .get_component(handle.entity.index)
                .map(|computed| computed.rect)
        })
}

fn row_click_change(world: &World, row: &RowUi, pointer: UiPoint) -> QuickSettingChange {
    let options = world
        .get_component_store::<UiWidget>()
        .and_then(|store| {
            store
                .get_component(row.control.entity.index)
                .and_then(|widget| match &widget.spec {
                    UiWidgetSpec::RadioGroup { options, .. } => Some(options.len()),
                    _ => None,
                })
        })
        .unwrap_or(0);
    if options > 0
        && let Some(rect) = row_rect(world, &row.control)
        && rect.contains(pointer)
    {
        let index = ((pointer.x - rect.x) / (rect.width / options as f32)).floor();
        if index >= 0.0 && (index as usize) < options {
            return QuickSettingChange::Set(index as usize);
        }
    }
    QuickSettingChange::Activate
}

fn set_cursor_grabbed(world: &mut World, grabbed: bool) {
    if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
        state.0 = grabbed;
    }
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.0.push(EngineEvent::CursorGrabbed(grabbed));
        events.0.push(EngineEvent::CursorVisible(!grabbed));
    }
}

fn release_cursor_for_menu(world: &mut World, ui: &mut QuickMenuUi) {
    if ui.saved_cursor_grab.is_some() {
        return;
    }
    if world
        .get_resource::<CursorGrabState>()
        .is_some_and(|state| state.0)
    {
        ui.saved_cursor_grab = Some(true);
        set_cursor_grabbed(world, false);
    }
}

fn restore_cursor_from_menu(world: &mut World, ui: &mut QuickMenuUi) {
    if let Some(grabbed) = ui.saved_cursor_grab.take() {
        set_cursor_grabbed(world, grabbed);
    }
}

/// Updates the quick menu and consumes its input edges.
///
/// Returns `true` when the menu was open at any point this frame. Callers use
/// that to publish modal input capture for the frame, including the frame that
/// closes the menu so the closing key does not leak into gameplay.
pub(crate) fn update(world: &mut World, input: &mut UiInputState) -> bool {
    init(world);
    let Some(mut ui) = world.get_resource::<QuickMenuUi>().map(|ui| (*ui).clone()) else {
        return false;
    };
    if !ensure_built(world, &mut ui) {
        world.insert_resource(ui);
        return false;
    }
    sync_layout(world, &ui);
    let mut state = world
        .get_resource::<QuickMenuState>()
        .map(|state| (*state).clone())
        .unwrap_or_default();
    let was_open = state.open;

    let gamepad = world
        .get_resource::<UiGamepadInput>()
        .map(|gamepad| *gamepad)
        .unwrap_or_default();

    // Open/close with the physical Backquote key or the L1+R1 controller chord.
    let backquote = input.key_down(UiKey::Backquote);
    let chord = gamepad.left_bumper && gamepad.right_bumper;
    let toggle = (backquote && !ui.previous_backquote) || (chord && !ui.previous_chord);
    ui.previous_backquote = backquote;
    ui.previous_chord = chord;
    if toggle {
        if state.open {
            state.close();
            restore_cursor_from_menu(world, &mut ui);
        } else {
            state.open();
            ignit_ui::blur(world);
            release_cursor_for_menu(world, &mut ui);
        }
        ui.up.reset();
        ui.down.reset();
        ui.left.reset();
        ui.right.reset();
    }
    let just_opened = toggle && state.open;

    // Edge tracking must run while closed too so a button held across the
    // open edge is not treated as a fresh activation.
    let south_edge = gamepad.south && !ui.previous_south;
    let east_edge = gamepad.east && !ui.previous_east;
    let start_edge = gamepad.start && !ui.previous_start;
    ui.previous_south = gamepad.south;
    ui.previous_east = gamepad.east;
    ui.previous_start = gamepad.start;

    let mut wheel_y = 0.0_f32;
    if state.open {
        let modifiers = input.modifiers;
        let mut query_changed = false;
        for key in input.keys_pressed.clone() {
            match key {
                UiKey::Character(character)
                    if !modifiers.ctrl && !modifiers.alt && !modifiers.super_key =>
                {
                    state.query.push(character);
                    query_changed = true;
                }
                UiKey::Space if !modifiers.ctrl && !modifiers.alt && !modifiers.super_key => {
                    state.query.push(' ');
                    query_changed = true;
                }
                UiKey::Backspace => {
                    state.query.pop();
                    query_changed = true;
                }
                UiKey::Delete if modifiers.ctrl => {
                    state.query.clear();
                    query_changed = true;
                }
                _ => {}
            }
        }
        if !input.text.is_empty() && !modifiers.ctrl && !modifiers.alt && !modifiers.super_key {
            state.query.push_str(&input.text);
            query_changed = true;
        }
        if query_changed {
            state.selected = 0;
        }

        let mut indices = current_indices(world, &state.query);
        let dt = world
            .get_resource::<DeltaTime>()
            .map(|time| time.0 as f32)
            .unwrap_or(0.016)
            .clamp(0.0, 0.1);

        let up = input.key_pressed(UiKey::ArrowUp)
            || (!just_opened
                && ui.up.pulse(
                    gamepad.dpad_up || gamepad.left_stick[1] > STICK_THRESHOLD,
                    dt,
                ));
        let down = input.key_pressed(UiKey::ArrowDown)
            || (!just_opened
                && ui.down.pulse(
                    gamepad.dpad_down || gamepad.left_stick[1] < -STICK_THRESHOLD,
                    dt,
                ));
        let left = input.key_pressed(UiKey::ArrowLeft)
            || (!just_opened
                && ui.left.pulse(
                    gamepad.dpad_left || gamepad.left_stick[0] < -STICK_THRESHOLD,
                    dt,
                ));
        let right = input.key_pressed(UiKey::ArrowRight)
            || (!just_opened
                && ui.right.pulse(
                    gamepad.dpad_right || gamepad.left_stick[0] > STICK_THRESHOLD,
                    dt,
                ));
        if up && !indices.is_empty() {
            state.selected = state.selected.saturating_sub(1);
        }
        if down && !indices.is_empty() {
            state.selected = (state.selected + 1).min(indices.len() - 1);
        }
        if left && !indices.is_empty() {
            apply_setting(
                world,
                &indices,
                state.selected,
                QuickSettingChange::Step(-1),
            );
            indices = current_indices(world, &state.query);
        }
        if right && !indices.is_empty() {
            apply_setting(world, &indices, state.selected, QuickSettingChange::Step(1));
            indices = current_indices(world, &state.query);
        }

        let activate = input.key_pressed(UiKey::Enter) || (!just_opened && south_edge);
        if activate && !indices.is_empty() {
            apply_setting(
                world,
                &indices,
                state.selected,
                QuickSettingChange::Activate,
            );
            indices = current_indices(world, &state.query);
        }

        if input.key_pressed(UiKey::Escape) || (!just_opened && (east_edge || start_edge)) {
            state.close();
            restore_cursor_from_menu(world, &mut ui);
        }

        if state.open {
            // Mouse hover/click rows. Clicking outside the panel closes the menu
            // like Escape. Skip pointer edges on the opening frame so a click
            // used to open the menu cannot also activate a row or close it.
            if !just_opened {
                let outside_panel = input.primary_pressed
                    && ui
                        .panel
                        .as_ref()
                        .and_then(|panel| row_rect(world, panel))
                        .is_some_and(|rect| !rect.contains(input.pointer));
                if outside_panel {
                    state.close();
                    restore_cursor_from_menu(world, &mut ui);
                } else {
                    let moved = input.pointer_delta.x != 0.0 || input.pointer_delta.y != 0.0;
                    if moved || input.primary_pressed {
                        for (visible_pos, &setting_index) in indices.iter().enumerate() {
                            let Some(row) = ui
                                .rows
                                .iter()
                                .find(|row| row.setting_index == setting_index)
                            else {
                                continue;
                            };
                            if row_rect(world, &row.handle)
                                .is_some_and(|rect| rect.contains(input.pointer))
                            {
                                if moved {
                                    state.selected = visible_pos;
                                }
                                if input.primary_pressed {
                                    state.selected = visible_pos;
                                    let change = row_click_change(world, row, input.pointer);
                                    apply_setting(world, &indices, state.selected, change);
                                }
                                break;
                            }
                        }
                    }
                }
            }
            wheel_y = input.wheel.y;
        }
        indices = current_indices(world, &state.query);
        if indices.is_empty() {
            state.selected = 0;
        } else {
            state.selected = state.selected.min(indices.len() - 1);
        }
    }

    // Refresh the visual list and visibility.
    let indices = current_indices(world, &state.query);
    let mut values: Vec<Option<QuickSettingValue>> = Vec::new();
    if let Some(registry) = world.get_resource::<QuickMenuRegistry>() {
        for setting in registry.settings() {
            values.push(setting.value(world));
        }
    }
    let visible_flags: Vec<bool> = ui
        .rows
        .iter()
        .map(|row| indices.contains(&row.setting_index))
        .collect();
    let mut section_visible: HashMap<&'static str, bool> = HashMap::new();
    for (row, visible) in ui.rows.iter().zip(visible_flags.iter().copied()) {
        if let Some(entry) = section_visible.get_mut(row.section) {
            *entry |= visible;
        } else {
            section_visible.insert(row.section, visible);
        }
    }
    let selected_setting = indices.get(state.selected).copied();
    let mut selected_y = 0.0_f32;
    let mut content_y = 0.0_f32;
    for (row_index, row) in ui.rows.iter().enumerate() {
        if let Some(header) = row.header.as_ref() {
            let show = state.open && section_visible.get(row.section).copied().unwrap_or(false);
            set_visible(header, world, show);
            if show {
                content_y += HEADER_HEIGHT + ROW_GAP;
            }
        }
        let visible = state.open && visible_flags.get(row_index).copied().unwrap_or(false);
        set_visible(&row.handle, world, visible);
        if visible {
            if row.setting_index == selected_setting.unwrap_or(usize::MAX) {
                selected_y = content_y;
            }
            content_y += ROW_HEIGHT + ROW_GAP;
            let value = values
                .get(row.setting_index)
                .and_then(|value| value.as_ref());
            update_row_control(world, row, value);
            set_style(
                &row.handle,
                world,
                row_style(selected_setting == Some(row.setting_index)),
            );
        }
    }

    let empty_visible = state.open && indices.is_empty();
    if let Some(empty) = ui.empty.as_ref() {
        set_visible(empty, world, empty_visible);
        if empty_visible {
            content_y += ROW_HEIGHT + ROW_GAP;
        }
    }

    if let Some(root) = ui.root.as_ref() {
        set_visible(root, world, state.open);
        if let Some(store) = world.get_component_store_mut::<UiWidget>()
            && let Some(widget) = store.get_mut_store().get_component_mut(root.entity.index)
            && let UiWidgetSpec::Modal { open } = &mut widget.spec
        {
            *open = state.open;
        }
    }
    if let Some(search) = ui.search.as_ref() {
        let text = if state.query.is_empty() {
            "Search settings...".to_string()
        } else {
            format!("Search: {}", state.query)
        };
        set_text(search, world, &text);
    }

    // Keep the selected row visible without recentering every hover; mouse
    // wheel scrolling moves the same list independently.
    let selection_changed = ui.last_selected != state.selected
        || ui.last_query != state.query
        || ui.last_open != state.open;
    if state.open {
        let current_scroll = ui.scroll.as_ref().and_then(|handle| handle.scroll(world));
        let viewport_height = current_scroll
            .map(|scroll| scroll.viewport_size.height)
            .filter(|height| *height > 1.0)
            .unwrap_or((PANEL_MAX_HEIGHT - 160.0).max(1.0));
        let offset = current_scroll.map(|scroll| scroll.offset.y).unwrap_or(0.0);
        let max_offset = (content_y - viewport_height).max(0.0);
        let target = if wheel_y != 0.0 {
            (offset + wheel_y).clamp(0.0, max_offset)
        } else if selection_changed && selected_y < offset {
            selected_y.clamp(0.0, max_offset)
        } else if selection_changed && selected_y + ROW_HEIGHT > offset + viewport_height {
            (selected_y + ROW_HEIGHT - viewport_height).clamp(0.0, max_offset)
        } else {
            offset.clamp(0.0, max_offset)
        };
        if let Some(scroll_handle) = ui.scroll.as_ref()
            && let Some(mut scroll) = scroll_handle.scroll(world)
            && (scroll.offset.y - target).abs() > 0.5
        {
            scroll.offset.y = target;
            scroll.clamp();
            scroll_handle.set_scroll(world, scroll);
        }
    }
    ui.last_selected = state.selected;
    ui.last_query = state.query.clone();
    ui.last_open = state.open;

    let active = was_open || state.open;
    if active {
        // The menu handled its own pointer, wheel, keyboard, and text input.
        // Remove those edges so underlying widgets, editors, and gameplay do
        // not also react to the same events.
        input.primary_pressed = false;
        input.primary_released = false;
        input.secondary_pressed = false;
        input.secondary_released = false;
        input.middle_pressed = false;
        input.middle_released = false;
        input.wheel = UiPoint::ZERO;
        input.keys_pressed.clear();
        input.text.clear();
    }
    if !state.open && ui.saved_cursor_grab.is_some() {
        restore_cursor_from_menu(world, &mut ui);
    }
    world.insert_resource(ui);
    world.insert_resource(state);
    active
}

#[cfg(test)]
mod tests {
    use ignit_ecs_bridge::{EngineEvents, WindowScaleFactor, WindowSize};
    use ignit_ui::{QuickSetting, UiInputCapture, UiWidget, UiWidgetSpec};

    use super::*;

    struct TestToggle {
        id: &'static str,
        section: &'static str,
        label: &'static str,
        tags: &'static [&'static str],
        value: fn(&World) -> Option<bool>,
        set: fn(&mut World, bool),
    }

    impl QuickSetting for TestToggle {
        fn id(&self) -> &'static str {
            self.id
        }
        fn section(&self) -> &'static str {
            self.section
        }
        fn label(&self) -> &'static str {
            self.label
        }
        fn tags(&self) -> &'static [&'static str] {
            self.tags
        }
        fn value(&self, world: &World) -> Option<QuickSettingValue> {
            (self.value)(world).map(QuickSettingValue::Toggle)
        }
        fn apply(&self, world: &mut World, change: QuickSettingChange) {
            if matches!(change, QuickSettingChange::Activate)
                && let Some(value) = (self.value)(world)
            {
                (self.set)(world, !value);
            }
        }
    }

    struct TestChoice;

    impl QuickSetting for TestChoice {
        fn id(&self) -> &'static str {
            "test.choice"
        }
        fn section(&self) -> &'static str {
            "Test menu"
        }
        fn label(&self) -> &'static str {
            "Mode"
        }
        fn tags(&self) -> &'static [&'static str] {
            &["mode", "sphere", "box"]
        }
        fn value(&self, world: &World) -> Option<QuickSettingValue> {
            world
                .get_resource::<TestState>()
                .map(|state| QuickSettingValue::Choice {
                    selected: state.mode,
                    labels: &["Off", "Spheres", "Boxes", "Both"],
                })
        }
        fn apply(&self, world: &mut World, change: QuickSettingChange) {
            if let Some(mut state) = world.get_resource_mut::<TestState>() {
                match change {
                    QuickSettingChange::Activate => {
                        state.mode = (state.mode as i32 + 1).rem_euclid(4) as usize;
                    }
                    QuickSettingChange::Step(delta) => {
                        state.mode = (state.mode as i32 + delta).rem_euclid(4) as usize;
                    }
                    QuickSettingChange::Set(index) if index < 4 => {
                        state.mode = index;
                    }
                    QuickSettingChange::Set(_) => {}
                }
            }
        }
    }

    #[derive(Default)]
    struct TestState {
        enabled: bool,
        mode: usize,
    }

    fn set_enabled(world: &mut World, value: bool) {
        if let Some(mut state) = world.get_resource_mut::<TestState>() {
            state.enabled = value;
        }
    }

    fn world() -> World {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(TestState::default());
        world.insert_resource(UiInputCapture::default());
        world.insert_resource(UiGamepadInput::default());
        world.insert_resource(DeltaTime(0.016));
        world.insert_resource(CursorGrabState(false));
        world.insert_resource(EngineEvents::default());
        if let Some(mut registry) = world.get_resource_mut::<QuickMenuRegistry>() {
            registry.register(Box::new(TestToggle {
                id: "test.enabled",
                section: "Test menu",
                label: "Enable widget",
                tags: &["widget", "sphere", "bounds"],
                value: |world| world.get_resource::<TestState>().map(|state| state.enabled),
                set: set_enabled,
            }));
            registry.register(Box::new(TestChoice));
        }
        world
    }

    fn add_extra_settings(world: &mut World, count: usize) {
        if let Some(mut registry) = world.get_resource_mut::<QuickMenuRegistry>() {
            for index in 0..count {
                registry.register(Box::new(TestToggle {
                    id: Box::leak(format!("test.extra.{index}").into_boxed_str()),
                    section: "Extra",
                    label: Box::leak(format!("Setting {index}").into_boxed_str()),
                    tags: &[],
                    value: |_| Some(false),
                    set: |_, _| {},
                }));
            }
        }
    }

    fn press(input: &mut UiInputState, key: UiKey) {
        input.press_key(key);
    }

    fn release(input: &mut UiInputState, key: UiKey) {
        input.release_key(key);
    }

    fn open_menu(world: &mut World, input: &mut UiInputState) {
        press(input, UiKey::Backquote);
        assert!(update(world, input));
        input.end_frame();
        release(input, UiKey::Backquote);
    }

    fn layout(world: &mut World) {
        let mut measure = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(world, &mut measure);
    }

    fn rect(world: &World, id: &str) -> UiRect {
        let handle =
            UiHandle::find(world, &UiId::from(id)).unwrap_or_else(|| panic!("{id} exists"));
        row_rect(world, &handle).unwrap_or_else(|| panic!("{id} has rect"))
    }

    fn control_spec(world: &World, id: &str) -> UiWidgetSpec {
        let handle =
            UiHandle::find(world, &UiId::from(id)).unwrap_or_else(|| panic!("{id} exists"));
        world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(handle.entity.index)
                    .map(|widget| widget.spec.clone())
            })
            .unwrap_or_else(|| panic!("{id} is a widget"))
    }

    fn text_of(world: &World, id: &str) -> String {
        let handle =
            UiHandle::find(world, &UiId::from(id)).unwrap_or_else(|| panic!("{id} exists"));
        world
            .get_component_store::<UiText>()
            .and_then(|store| {
                store
                    .get_component(handle.entity.index)
                    .map(|text| text.value.clone())
            })
            .unwrap_or_else(|| panic!("{id} has text"))
    }

    #[test]
    fn first_typed_key_on_the_opening_frame_is_not_swallowed() {
        let mut world = world();
        let mut input = UiInputState::default();
        press(&mut input, UiKey::Backquote);
        press(&mut input, UiKey::Character('m'));
        assert!(update(&mut world, &mut input));
        let state = world.get_resource::<QuickMenuState>().unwrap();
        assert!(state.open);
        assert_eq!(state.query, "m");
    }

    #[test]
    fn backquote_toggles_the_menu_and_consumes_edges() {
        let mut world = world();
        let mut input = UiInputState::default();
        press(&mut input, UiKey::Backquote);
        assert!(update(&mut world, &mut input));
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(input.keys_pressed.is_empty());

        input.end_frame();
        release(&mut input, UiKey::Backquote);
        assert!(update(&mut world, &mut input));
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);

        press(&mut input, UiKey::Backquote);
        assert!(update(&mut world, &mut input));
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(!update(&mut world, &mut input));
    }

    #[test]
    fn typing_filters_with_spaces_and_activation_flips_toggles() {
        let mut world = world();
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);

        for key in [
            UiKey::Character('S'),
            UiKey::Character('p'),
            UiKey::Character('h'),
            UiKey::Character('e'),
            UiKey::Character('r'),
            UiKey::Character('e'),
            UiKey::Space,
            UiKey::Character('b'),
            UiKey::Character('o'),
            UiKey::Character('u'),
            UiKey::Character('n'),
            UiKey::Character('d'),
            UiKey::Character('s'),
        ] {
            press(&mut input, key);
        }
        update(&mut world, &mut input);
        {
            let state = world.get_resource::<QuickMenuState>().unwrap();
            assert_eq!(state.query, "Sphere bounds");
            assert_eq!(state.selected, 0);
        }
        assert!(input.keys_pressed.is_empty());

        let indices = filtered_indices(
            &world.get_resource::<QuickMenuRegistry>().unwrap(),
            &world,
            "Sphere bounds",
        );
        assert_eq!(indices.len(), 1);

        input.end_frame();
        press(&mut input, UiKey::Enter);
        update(&mut world, &mut input);
        assert!(world.get_resource::<TestState>().unwrap().enabled);
    }

    #[test]
    fn choice_rows_cycle_with_left_right_and_enter() {
        let mut world = world();
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);

        for key in [
            UiKey::Character('m'),
            UiKey::Character('o'),
            UiKey::Character('d'),
            UiKey::Character('e'),
        ] {
            press(&mut input, key);
        }
        update(&mut world, &mut input);
        input.end_frame();

        press(&mut input, UiKey::Enter);
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<TestState>().unwrap().mode, 1);
        input.end_frame();

        press(&mut input, UiKey::ArrowRight);
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<TestState>().unwrap().mode, 2);
        input.end_frame();

        press(&mut input, UiKey::ArrowLeft);
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<TestState>().unwrap().mode, 1);
        input.end_frame();

        press(&mut input, UiKey::Escape);
        update(&mut world, &mut input);
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
    }

    #[test]
    fn controller_chord_navigation_and_close_buttons_work() {
        let mut world = world();
        let mut input = UiInputState::default();
        let mut gamepad = UiGamepadInput {
            left_bumper: true,
            right_bumper: true,
            ..Default::default()
        };
        world.insert_resource(gamepad);
        assert!(update(&mut world, &mut input));
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        input.end_frame();

        gamepad.left_bumper = false;
        gamepad.right_bumper = false;
        world.insert_resource(gamepad);
        input.end_frame();
        update(&mut world, &mut input);

        // South activates the first row.
        gamepad.south = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert!(world.get_resource::<TestState>().unwrap().enabled);
        input.end_frame();
        update(&mut world, &mut input);

        gamepad.south = false;
        gamepad.dpad_down = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<QuickMenuState>().unwrap().selected, 1);
        input.end_frame();

        gamepad.dpad_down = false;
        gamepad.dpad_right = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<TestState>().unwrap().mode, 1);
        input.end_frame();
        update(&mut world, &mut input);

        gamepad.dpad_right = false;
        gamepad.east = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);

        // Open again and close with Start.
        gamepad.east = false;
        gamepad.left_bumper = true;
        gamepad.right_bumper = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        input.end_frame();
        gamepad.left_bumper = false;
        gamepad.right_bumper = false;
        gamepad.start = true;
        world.insert_resource(gamepad);
        update(&mut world, &mut input);
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
    }

    #[test]
    fn rows_use_real_toggle_and_radio_controls() {
        let mut world = world();
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);

        assert!(matches!(
            control_spec(&world, "__quick_menu_control_0"),
            UiWidgetSpec::Toggle { on: false }
        ));
        assert!(matches!(
            control_spec(&world, "__quick_menu_control_1"),
            UiWidgetSpec::RadioGroup {
                selected: 0,
                horizontal: true,
                ..
            }
        ));

        let row = rect(&world, "__quick_menu_row_0");
        input.pointer = UiPoint::new(row.x + 20.0, row.y + row.height * 0.5);
        input.pointer_delta = UiPoint::new(1.0, 0.0);
        input.primary_pressed = true;
        update(&mut world, &mut input);
        assert!(world.get_resource::<TestState>().unwrap().enabled);
        input.end_frame();
        layout(&mut world);
        assert!(matches!(
            control_spec(&world, "__quick_menu_control_0"),
            UiWidgetSpec::Toggle { on: true }
        ));
    }

    #[test]
    fn mouse_click_toggles_and_selects_choices_and_outside_click_closes() {
        let mut world = world();
        world.insert_resource(CursorGrabState(true));
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);

        let row = rect(&world, "__quick_menu_row_0");
        input.pointer = UiPoint::new(row.x + 20.0, row.y + row.height * 0.5);
        input.pointer_delta = UiPoint::new(1.0, 0.0);
        input.primary_pressed = true;
        update(&mut world, &mut input);
        assert!(world.get_resource::<TestState>().unwrap().enabled);
        input.end_frame();
        layout(&mut world);

        // Clicking the third radio option selects it directly.
        let control = rect(&world, "__quick_menu_control_1");
        input.pointer = UiPoint::new(
            control.x + control.width * 0.625,
            control.y + control.height * 0.5,
        );
        input.pointer_delta = UiPoint::new(1.0, 0.0);
        input.primary_pressed = true;
        update(&mut world, &mut input);
        assert_eq!(world.get_resource::<TestState>().unwrap().mode, 2);
        input.end_frame();

        // Clicking outside the panel closes the menu and consumes the click.
        input.pointer = UiPoint::new(1.0, 1.0);
        input.pointer_delta = UiPoint::new(1.0, 1.0);
        input.primary_pressed = true;
        assert!(update(&mut world, &mut input));
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(world.get_resource::<CursorGrabState>().unwrap().0);
        assert!(!input.primary_pressed);
    }

    #[test]
    fn click_inside_panel_background_keeps_menu_open() {
        let mut world = world();
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);

        let panel = rect(&world, PANEL_ID);
        input.pointer = UiPoint::new(panel.x + 4.0, panel.y + panel.height - 4.0);
        input.pointer_delta = UiPoint::new(1.0, 0.0);
        input.primary_pressed = true;
        assert!(update(&mut world, &mut input));
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(!input.primary_pressed);
        let state = world.get_resource::<TestState>().unwrap();
        assert!(!state.enabled);
        assert_eq!(state.mode, 0);
    }

    #[test]
    fn opening_click_does_not_close_or_activate_the_menu() {
        let mut world = world();
        let mut input = UiInputState::default();
        press(&mut input, UiKey::Backquote);
        input.pointer = UiPoint::new(1.0, 1.0);
        input.pointer_delta = UiPoint::new(1.0, 1.0);
        input.primary_pressed = true;
        assert!(update(&mut world, &mut input));
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(!input.primary_pressed);
        let state = world.get_resource::<TestState>().unwrap();
        assert!(!state.enabled);
        assert_eq!(state.mode, 0);
    }

    #[test]
    fn rebuilds_when_settings_are_registered_later() {
        let mut world = world();
        let mut input = UiInputState::default();
        update(&mut world, &mut input);
        let root = UiHandle::find(&world, &UiId::from(ROOT_ID)).expect("menu built");
        let widget = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(root.entity.index).cloned())
            .expect("modal widget");
        assert!(matches!(widget.spec, UiWidgetSpec::Modal { open: false }));

        if let Some(mut registry) = world.get_resource_mut::<QuickMenuRegistry>() {
            registry.register(Box::new(TestToggle {
                id: "test.late",
                section: "Late",
                label: "Late setting",
                tags: &[],
                value: |_| Some(false),
                set: |_, _| {},
            }));
        }
        update(&mut world, &mut input);
        assert!(UiHandle::find(&world, &UiId::from("__quick_menu_row_2")).is_some());
    }

    #[test]
    fn open_menu_consumes_input_edges_for_the_frame() {
        let mut world = world();
        let mut input = UiInputState::default();
        press(&mut input, UiKey::Backquote);
        press(&mut input, UiKey::Character('a'));
        input.primary_pressed = true;
        input.wheel = UiPoint::new(0.0, -40.0);
        let active = update(&mut world, &mut input);
        assert!(active);
        assert!(world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(input.keys_pressed.is_empty());
        assert!(!input.primary_pressed);
        assert_eq!(input.wheel, UiPoint::ZERO);

        input.end_frame();
        release(&mut input, UiKey::Backquote);
        update(&mut world, &mut input);
        press(&mut input, UiKey::Backquote);
        let active = update(&mut world, &mut input);
        assert!(active);
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(input.keys_pressed.is_empty());
    }

    #[test]
    fn panel_centers_fits_the_window_and_scrolls_with_the_wheel() {
        let mut world = world();
        add_extra_settings(&mut world, 28);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1920, 1080)));
        world.insert_resource(WindowScaleFactor(1.0));
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);

        let panel = rect(&world, PANEL_ID);
        assert!((panel.x + panel.width * 0.5 - 960.0).abs() < 0.5);
        assert!((panel.y + panel.height * 0.5 - 540.0).abs() < 0.5);
        assert_eq!((panel.width, panel.height), (620.0, 520.0));

        let footer = rect(&world, FOOTER_ID);
        assert!(footer.x >= panel.x && footer.x + footer.width <= panel.x + panel.width);
        assert!(footer.y >= panel.y && footer.y + footer.height <= panel.y + panel.height);

        let scroll_handle = UiHandle::find(&world, &UiId::from(SCROLL_ID)).unwrap();
        let scroll = scroll_handle.scroll(&world).unwrap();
        assert!(scroll.content_size.height > scroll.viewport_size.height);
        let before = rect(&world, "__quick_menu_row_20");

        input.wheel = UiPoint::new(0.0, 80.0);
        update(&mut world, &mut input);
        input.end_frame();
        layout(&mut world);
        let scroll = scroll_handle.scroll(&world).unwrap();
        assert!(scroll.offset.y > 0.0);
        let after = rect(&world, "__quick_menu_row_20");
        assert!(after.y < before.y);
    }

    #[test]
    fn panel_shrinks_to_fit_small_windows() {
        let mut world = world();
        world.insert_resource(WindowSize(cgmath::Vector2::new(640, 480)));
        world.insert_resource(WindowScaleFactor(1.0));
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);
        let panel = rect(&world, PANEL_ID);
        assert!(panel.width <= 640.0 && panel.height <= 480.0);
        assert!((panel.x + panel.width * 0.5 - 320.0).abs() < 0.5);
        assert!((panel.y + panel.height * 0.5 - 240.0).abs() < 0.5);
        let footer = rect(&world, FOOTER_ID);
        assert!(footer.y + footer.height <= panel.y + panel.height);
    }

    #[test]
    fn hovering_visible_rows_does_not_scroll_and_both_hints_are_visible() {
        let mut world = world();
        add_extra_settings(&mut world, 28);
        world.insert_resource(WindowSize(cgmath::Vector2::new(1280, 720)));
        world.insert_resource(WindowScaleFactor(1.0));
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        layout(&mut world);
        assert_eq!(text_of(&world, FOOTER_KEYBOARD_ID), KEYBOARD_HINT);
        assert_eq!(text_of(&world, FOOTER_CONTROLLER_ID), CONTROLLER_HINT);

        let row = rect(&world, "__quick_menu_row_8");
        input.pointer = UiPoint::new(row.x + 20.0, row.y + row.height * 0.5);
        input.pointer_delta = UiPoint::new(1.0, 0.0);
        update(&mut world, &mut input);
        input.end_frame();
        let scroll = UiHandle::find(&world, &UiId::from(SCROLL_ID))
            .unwrap()
            .scroll(&world)
            .unwrap();
        assert_eq!(scroll.offset.y, 0.0);
        assert_eq!(world.get_resource::<QuickMenuState>().unwrap().selected, 8);
    }

    #[test]
    fn opening_releases_cursor_grab_and_closing_restores_it() {
        let mut world = world();
        world.insert_resource(CursorGrabState(true));
        let mut input = UiInputState::default();
        open_menu(&mut world, &mut input);
        assert!(!world.get_resource::<CursorGrabState>().unwrap().0);
        assert!(
            world
                .get_resource::<EngineEvents>()
                .unwrap()
                .0
                .iter()
                .any(|event| matches!(event, EngineEvent::CursorGrabbed(false)))
        );

        if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
            events.0.clear();
        }
        input.end_frame();
        press(&mut input, UiKey::Escape);
        update(&mut world, &mut input);
        assert!(!world.get_resource::<QuickMenuState>().unwrap().open);
        assert!(world.get_resource::<CursorGrabState>().unwrap().0);
        assert!(
            world
                .get_resource::<EngineEvents>()
                .unwrap()
                .0
                .iter()
                .any(|event| matches!(event, EngineEvent::CursorGrabbed(true)))
        );
    }
}
