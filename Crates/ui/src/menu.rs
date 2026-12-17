//! Resource-driven menu bar with nested submenus.
//!
//! Hosts insert a [`UiMenuBar`] resource, bump [`UiMenuBar::revision`] when the
//! model changes, and call [`update`] from a UI system after the core UI update.
//! Leaf items carry a `UiAction`; selecting one emits the usual
//! [`UiEvent::Action`].

use crate::document::{UiDocumentNode, spawn_subtree};
use crate::events::UiEvent;
use crate::forest::UiForest;
use crate::geometry::UiPoint;
use crate::id::UiId;
use crate::input::UiInputState;
use crate::layout::{UiAlign, UiDimension, UiEdges, UiJustify, UiLayout, UiLengthPercentage};
use crate::node::{UiAction, UiComputed, UiNode};
use crate::style::{UiColor, UiStyle, UiTextStyle};
use crate::widgets::UiWidgetSpec;
use ignit_ecs::{Entity, World};

const BAR_BUTTON_PREFIX: &str = "__ui_menu_button_";
const ITEM_PREFIX: &str = "__ui_menu_item_";
const POPUP_PREFIX: &str = "__ui_menu_popup_";
const POPUP_WIDTH: f32 = 230.0;
const ROW_HEIGHT: f32 = 26.0;
const POPUP_PADDING: f32 = 6.0;
const POPUP_GAP: f32 = 1.0;

/// One menu-bar entry.
#[derive(Clone, Debug, Default)]
pub struct UiMenu {
    /// Menu title shown in the menu bar.
    pub title: String,
    /// Top-level items shown in this menu.
    pub items: Vec<UiMenuItem>,
}

/// One selectable menu row. Items with `children` open a submenu.
#[derive(Clone, Debug, Default)]
pub struct UiMenuItem {
    /// Item label.
    pub label: String,
    /// Optional shortcut hint displayed right-aligned.
    pub shortcut: Option<String>,
    /// Optional action name emitted when selected.
    pub action: Option<String>,
    /// Whether the item can be selected.
    pub enabled: bool,
    /// Nested submenu items; non-empty items open a submenu.
    pub children: Vec<UiMenuItem>,
}

impl UiMenuItem {
    /// Creates a selectable leaf item with `label` and action name.
    pub fn action(label: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: Some(action.into()),
            enabled: true,
            ..Default::default()
        }
    }

    /// Creates a submenu row containing `children`.
    pub fn submenu(label: impl Into<String>, children: Vec<UiMenuItem>) -> Self {
        Self {
            label: label.into(),
            children,
            enabled: true,
            ..Default::default()
        }
    }

    /// Sets a shortcut hint.
    pub fn shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Disables the item.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    fn is_submenu(&self) -> bool {
        !self.children.is_empty()
    }
}

/// Menu bar state stored as an ECS resource.
#[derive(Clone, Debug)]
pub struct UiMenuBar {
    /// Node that owns the horizontal menu buttons.
    pub host: UiId,
    /// Menu-bar menus in display order.
    pub menus: Vec<UiMenu>,
    /// Bump when `menus` changes so the bar is rebuilt.
    pub revision: u64,
    open: Option<Vec<usize>>,
    synced_revision: u64,
    open_synced: Option<Vec<usize>>,
    bar_buttons: Vec<Entity>,
    popups: Vec<Entity>,
}

impl UiMenuBar {
    /// Creates a menu bar hosted by `host`.
    pub fn new(host: impl Into<UiId>, menus: Vec<UiMenu>) -> Self {
        Self {
            host: host.into(),
            menus,
            revision: 1,
            open: None,
            synced_revision: 0,
            open_synced: None,
            bar_buttons: Vec::new(),
            popups: Vec::new(),
        }
    }

    /// Replaces the menus and bumps the rebuild revision.
    pub fn set_menus(&mut self, menus: Vec<UiMenu>) {
        self.menus = menus;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Whether a menu or submenu is currently open.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Closes the open menu.
    pub fn close(&mut self) {
        self.open = None;
    }
}

/// Handles menu interaction and synchronizes the generated nodes.
///
/// Call once per UI frame after `ignit_ui::update` so the events and computed
/// rectangles are current. Menu popups become clickable on the following frame.
pub fn update(world: &mut World) {
    let Some(mut bar) = world.get_resource::<UiMenuBar>().map(|bar| (*bar).clone()) else {
        return;
    };
    let input = world
        .get_resource::<UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    let events: Vec<UiEvent> = world
        .get_resource::<ignit_ecs::Events<UiEvent>>()
        .map(|events| events.read().cloned().collect())
        .unwrap_or_default();

    interact(world, &mut bar, &input, &events);

    if bar.revision != bar.synced_revision {
        rebuild_bar(world, &mut bar);
        bar.synced_revision = bar.revision;
        bar.open_synced = None;
    }
    apply_bar_styles(world, &bar);
    if bar.open != bar.open_synced {
        clear_popups(world, &mut bar);
        bar.open_synced = bar.open.clone();
    }
    if bar.open.is_some() && bar.popups.is_empty() {
        build_popups(world, &mut bar);
    }
    world.insert_resource(bar);
}

/// Applies the open/closed state to the bar buttons without rebuilding them.
///
/// Rebuilding would drop the computed rectangles `build_popups` reads for its
/// anchor, so only the class list changes here.
fn apply_bar_styles(world: &mut World, bar: &UiMenuBar) {
    let open = bar.open.as_ref().and_then(|path| path.first().copied());
    for (index, entity) in bar.bar_buttons.iter().enumerate() {
        let class = if open == Some(index) {
            "menu_bar_button_open"
        } else {
            "menu_bar_button"
        };
        set_class(world, *entity, class);
    }
}

fn set_class(world: &mut World, entity: Entity, class: &str) {
    let changed = {
        let Some(store) = world.get_component_store_mut::<UiStyle>() else {
            return;
        };
        let Some(style) = store.get_mut_store().get_component_mut(entity.index) else {
            return;
        };
        if style.classes.len() == 1 && style.classes[0] == class {
            false
        } else {
            style.classes.clear();
            style.classes.push(class.to_string());
            true
        }
    };
    if changed && let Some(store) = world.get_component_store_mut::<crate::node::UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | crate::node::UiDirty::PAINT;
        store.attach(entity.index, next);
    }
}

fn interact(world: &World, bar: &mut UiMenuBar, input: &UiInputState, events: &[UiEvent]) {
    for event in events {
        match event {
            UiEvent::Click { id, .. } => {
                let id = id.as_str();
                if let Some(index) = button_index(id) {
                    bar.open = if bar.open.as_deref() == Some(&[index]) {
                        None
                    } else {
                        Some(vec![index])
                    };
                } else if let Some(path) = item_path(id) {
                    if let Some(item) = item_at(&bar.menus, &path)
                        && item.is_submenu()
                    {
                        bar.open = Some(path);
                    } else {
                        bar.open = None;
                    }
                }
            }
            UiEvent::Hover { id, .. } => {
                if let Some(path) = item_path(id.as_str())
                    && bar
                        .open
                        .as_ref()
                        .is_some_and(|open| open.len() < path.len() && path.starts_with(open))
                    && let Some(item) = item_at(&bar.menus, &path)
                    && item.is_submenu()
                {
                    bar.open = Some(path);
                }
            }
            UiEvent::Action { .. } if bar.open.is_some() => {
                bar.open = None;
            }
            _ => {}
        }
    }
    // Submenus expand as soon as the pointer rests on their row. Top-level
    // menus do not switch on hover; only the open popup's rows react.
    if bar.open.is_some()
        && let Some(hit) = crate::input::hit_test(world, input.pointer)
        && let Some(path) = item_path(hit.id.as_str())
        && let Some(open) = bar.open.as_ref()
        && path.len() > open.len()
        && path.starts_with(open)
        && item_at(&bar.menus, &path).is_some_and(UiMenuItem::is_submenu)
    {
        bar.open = Some(path);
    }
    if input.key_pressed(crate::input::UiKey::Escape) {
        bar.open = None;
    }
    if input.primary_pressed && bar.open.is_some() && !pointer_in_menu(world, bar, input.pointer) {
        bar.open = None;
    }
}

fn button_index(id: &str) -> Option<usize> {
    id.strip_prefix(BAR_BUTTON_PREFIX)?.parse().ok()
}

fn item_path(id: &str) -> Option<Vec<usize>> {
    let rest = id.strip_prefix(ITEM_PREFIX)?;
    let mut path = Vec::new();
    for part in rest.split('_') {
        path.push(part.parse().ok()?);
    }
    (!path.is_empty()).then_some(path)
}

fn item_at<'a>(menus: &'a [UiMenu], path: &[usize]) -> Option<&'a UiMenuItem> {
    let (menu, rest) = path.split_first()?;
    let mut item = menus.get(*menu)?.items.get(*rest.first()?)?;
    for index in rest.iter().skip(1) {
        item = item.children.get(*index)?;
    }
    Some(item)
}

fn pointer_in_menu(world: &World, bar: &UiMenuBar, point: UiPoint) -> bool {
    let computed = world.get_component_store::<UiComputed>();
    let Some(computed) = computed else {
        return true;
    };
    bar.bar_buttons
        .iter()
        .chain(bar.popups.iter())
        .any(|entity| {
            computed
                .get_component(entity.index)
                .is_some_and(|computed| computed.is_hit(point))
        })
}

fn rebuild_bar(world: &mut World, bar: &mut UiMenuBar) {
    let Some(host) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&bar.host))
    else {
        return;
    };
    clear_children(world, host);
    bar.bar_buttons.clear();
    let mut nodes = Vec::new();
    for (index, menu) in bar.menus.iter().enumerate() {
        let id = format!("{BAR_BUTTON_PREFIX}{index}");
        let node = UiDocumentNode::new(id.clone())
            .layout(
                UiLayout::row()
                    .height(28.0)
                    .padding_edges(UiEdges {
                        left: UiLengthPercentage::Length(10.0),
                        right: UiLengthPercentage::Length(10.0),
                        top: UiLengthPercentage::Zero,
                        bottom: UiLengthPercentage::Zero,
                    })
                    .justify(UiJustify::Center)
                    .align_items(UiAlign::Center)
                    .shrink(0.0),
            )
            .widget(UiWidgetSpec::Button {
                label: menu.title.clone(),
            })
            .focusable()
            .style(UiStyle::default().class("menu_bar_button"))
            .child(
                UiDocumentNode::new(format!("{id}_label"))
                    .text(menu.title.clone())
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 13.0,
                        ..Default::default()
                    })),
            );
        nodes.push(node);
    }
    for node in &nodes {
        let entity = spawn_subtree(world, node, host);
        bar.bar_buttons.push(entity);
    }
}

fn build_popups(world: &mut World, bar: &mut UiMenuBar) {
    let Some(path) = bar.open.clone() else {
        return;
    };
    let Some(host) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&bar.host))
    else {
        return;
    };
    let Some(root) = root_of(world, host) else {
        return;
    };
    let Some(button_index) = path.first() else {
        return;
    };
    let Some(button) = bar.bar_buttons.get(*button_index).copied() else {
        return;
    };
    let Some(button_rect) = ({
        let computed = world.get_component_store::<UiComputed>();
        computed.and_then(|computed| computed.get_component(button.index).map(|c| c.rect))
    }) else {
        return;
    };
    let mut origin = UiPoint::new(button_rect.x, button_rect.y + button_rect.height);

    for depth in 0..path.len() {
        let prefix = &path[..=depth];
        let menu = match bar.menus.get(prefix[0]) {
            Some(menu) => menu,
            None => break,
        };
        let items = match item_list(&menu.items, &prefix[1..]) {
            Some(items) => items,
            None => break,
        };
        let height = POPUP_PADDING * 2.0
            + items.len() as f32 * ROW_HEIGHT
            + (items.len().saturating_sub(1)) as f32 * POPUP_GAP;
        let popup_id = format!("{POPUP_PREFIX}{}", path_key(prefix));
        let mut list = UiDocumentNode::new(format!("{popup_id}_list"))
            .layout(UiLayout::column().width_full().gap(POPUP_GAP));
        for (index, item) in items.iter().enumerate() {
            let mut item_path = prefix.to_vec();
            item_path.push(index);
            let id = format!("{ITEM_PREFIX}{}", path_key(&item_path));
            let mut row = UiDocumentNode::new(id.clone())
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(ROW_HEIGHT)
                        .padding_edges(UiEdges {
                            left: UiLengthPercentage::Length(8.0),
                            right: UiLengthPercentage::Length(8.0),
                            top: UiLengthPercentage::Zero,
                            bottom: UiLengthPercentage::Zero,
                        })
                        .gap(8.0)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .focusable()
                .style(if item.enabled {
                    UiStyle::default().class("menu_item")
                } else {
                    UiStyle::default().padding_text(UiTextStyle {
                        color: UiColor::token("text_muted"),
                        ..Default::default()
                    })
                });
            if item.enabled
                && let Some(action) = &item.action
            {
                row = row.action(UiAction::new(action.clone()));
            }
            row = row
                .child(
                    UiDocumentNode::new(format!("{id}_label"))
                        .layout(UiLayout::default().grow())
                        .text(item.label.clone())
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            ..Default::default()
                        })),
                )
                .child(
                    UiDocumentNode::new(format!("{id}_hint"))
                        .layout(UiLayout::default().shrink(0.0))
                        .text(if item.is_submenu() {
                            "›".to_string()
                        } else {
                            item.shortcut.clone().unwrap_or_default()
                        })
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 12.0,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        })),
                );
            list = list.child(row);
        }
        let popup = UiDocumentNode::new(popup_id)
            .layout(
                UiLayout::column()
                    .absolute()
                    .inset(UiEdges {
                        left: UiDimension::Length(origin.x),
                        right: UiDimension::Auto,
                        top: UiDimension::Length(origin.y),
                        bottom: UiDimension::Auto,
                    })
                    .size(POPUP_WIDTH, height)
                    .padding(POPUP_PADDING),
            )
            .widget(UiWidgetSpec::Menu { open: true })
            .style(UiStyle::default().class("panel"))
            .child(list);
        let entity = spawn_subtree(world, &popup, root);
        bar.popups.push(entity);

        let Some(next_item) = path.get(depth + 1) else {
            break;
        };
        origin = UiPoint::new(
            origin.x + POPUP_WIDTH - 6.0,
            origin.y + POPUP_PADDING + *next_item as f32 * (ROW_HEIGHT + POPUP_GAP),
        );
    }
}

fn item_list<'a>(items: &'a [UiMenuItem], path: &[usize]) -> Option<&'a [UiMenuItem]> {
    if path.is_empty() {
        return Some(items);
    }
    let mut current = items;
    let mut item = None;
    for index in path {
        item = current.get(*index);
        current = &item?.children;
    }
    item.map(|item| item.children.as_slice())
}

fn path_key(path: &[usize]) -> String {
    path.iter()
        .map(|index| index.to_string())
        .collect::<Vec<_>>()
        .join("_")
}

fn root_of(world: &World, mut entity: Entity) -> Option<Entity> {
    let nodes = world.get_component_store::<UiNode>()?;
    while let Some(parent) = nodes
        .get_component(entity.index)
        .and_then(|node| node.parent)
    {
        entity = parent;
    }
    Some(entity)
}

fn clear_popups(world: &mut World, bar: &mut UiMenuBar) {
    for entity in bar.popups.drain(..) {
        crate::document::despawn_subtree(world, entity);
    }
}

fn clear_children(world: &mut World, parent: Entity) {
    let children = world
        .get_component_store::<UiNode>()
        .and_then(|store| {
            store
                .get_component(parent.index)
                .map(|node| node.children.clone())
        })
        .unwrap_or_default();
    if let Some(store) = world.get_component_store_mut::<UiNode>()
        && let Some(node) = store.get_mut_store().get_component_mut(parent.index)
    {
        node.children.clear();
    }
    for child in children {
        crate::document::despawn_subtree(world, child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UiBuilder, UiFallbackTextMeasure, UiLayout};

    fn menu_world() -> World {
        let mut world = World::new();
        crate::init(&mut world);
        let root = UiDocumentNode::new("root")
            .layout(UiLayout::column().size(800.0, 600.0))
            .child(UiDocumentNode::new("menu_host").layout(UiLayout::row().height(32.0)));
        let mut root = root;
        root.view = Some(crate::UiView::new(800.0, 600.0));
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = UiFallbackTextMeasure;
        crate::update(&mut world, &mut text);
        let menus = vec![UiMenu {
            title: "File".into(),
            items: vec![
                UiMenuItem::action("Save", "file.save").shortcut("Ctrl+S"),
                UiMenuItem::submenu("Open", vec![UiMenuItem::action("Scene", "file.open.scene")]),
            ],
        }];
        world.insert_resource(UiMenuBar::new("menu_host", menus));
        update(&mut world);
        let mut text = UiFallbackTextMeasure;
        crate::update(&mut world, &mut text);
        world
    }

    #[test]
    fn bar_builds_and_menu_opens() {
        let mut world = menu_world();
        {
            let forest = world.get_resource::<UiForest>().unwrap();
            assert!(forest.find(&"__ui_menu_button_0".into()).is_some());
        }
        let click = UiEvent::Click {
            entity: Entity::new(0, 0),
            id: UiId::from("__ui_menu_button_0"),
        };
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(click);
        update(&mut world);
        let forest = world.get_resource::<UiForest>().unwrap();
        assert!(forest.find(&"__ui_menu_popup_0".into()).is_some());
        assert!(forest.find(&"__ui_menu_item_0_0".into()).is_some());
    }

    #[test]
    fn hovering_a_submenu_row_expands_it() {
        let mut world = menu_world();
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UiId::from("__ui_menu_button_0"),
            });
        update(&mut world);
        let mut text = UiFallbackTextMeasure;
        crate::update(&mut world, &mut text);

        let (point, rect) = {
            let forest = world.get_resource::<UiForest>().unwrap();
            let entity = forest.find(&"__ui_menu_item_0_1".into()).unwrap();
            let computed = world.get_component_store::<UiComputed>().unwrap();
            let rect = computed.get_component(entity.index).unwrap().rect;
            (
                UiPoint::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
                rect,
            )
        };
        assert!(rect.width > 0.0 && rect.height > 0.0);
        world.get_resource_mut::<UiInputState>().unwrap().pointer = point;
        update(&mut world);

        let forest = world.get_resource::<UiForest>().unwrap();
        assert!(forest.find(&"__ui_menu_popup_0_1".into()).is_some());
    }

    #[test]
    fn submenu_opens_and_action_closes() {
        let mut world = menu_world();
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UiId::from("__ui_menu_button_0"),
            });
        update(&mut world);
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UiId::from("__ui_menu_item_0_1"),
            });
        update(&mut world);
        {
            let forest = world.get_resource::<UiForest>().unwrap();
            assert!(forest.find(&"__ui_menu_popup_0_1".into()).is_some());
        }
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Action {
                entity: Entity::new(0, 0),
                id: UiId::from("__ui_menu_item_0_1_0"),
                action: UiAction::new("file.open.scene"),
            });
        update(&mut world);
        assert!(!world.get_resource::<UiMenuBar>().unwrap().is_open());
    }
}
