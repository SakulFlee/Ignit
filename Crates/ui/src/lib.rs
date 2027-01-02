//! # Ignit UI core
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/ui/>
//!
//!
//! ECS-native retained UI: documents, Taffy layout, themes, focus, input
//! routing, and a renderer-agnostic draw list. The text and renderer crates
//! consume [`UiDrawList`] and implement [`UiTextMeasure`].
//!
//! The core does not know about wgpu or winit. `ignit_app` owns the UI phase
//! and feeds [`UiInputState`]; `ignit_ui_render` records the draw list into the
//! main scene encoder.
//!
//! ## Key types and model
//!
//! - [`UiNode`]/[`UiDocument`] describe and spawn the retained node hierarchy;
//!   [`UiForest`] indexes roots and stable [`UiId`]s.
//! - [`UiLayout`] is the serializable Taffy layout description, and
//!   [`UiLayoutEngine`] reconciles dirty nodes into [`UiComputed`] rectangles.
//! - [`UiTheme`], [`UiStyle`], and classes resolve tokens into
//!   [`UiResolvedStyle`] paint and text values.
//! - [`UiWidgetSpec`] configures built-in widgets; widget state machines emit
//!   semantic [`UiEvent`]s and [`UiAction`]s instead of storing callbacks.
//! - [`UiFocusState`], [`UiInputState`], [`process_pointer`], and
//!   [`UiInputCapture`] route pointer, keyboard, text, and wheel input.
//! - [`dock`] provides [`UiDockLayout`] and [`UiDockState`], and publishes
//!   [`UiViewportRect`] for the 3D scene when docking is enabled.
//! - [`quick_menu`], [`menu`], and [`notifications`] provide searchable
//!   settings, menu bars, and transient overlay cards.
//!
//! ## Runtime phase order
//!
//! The application runs the core schedule, then the `UiSchedule` UI phase, then
//! the game schedule. After window input is collected, the UI phase executes
//! in this order: reconcile the forest and spawn/despawn nodes, resolve styles,
//! run layout when dirty, hit-test and route pointer input, update focus and
//! keyboard navigation, advance widget state, and finally build the sorted
//! draw list. Same-frame pointer and keyboard edge state remains available in
//! [`UiFrameInput`] to UI systems running later; [`UiInputState`] clears edges
//! at the end of the pass. A focused text field masks game keyboard input
//! through [`UiInputCapture`], so the game schedule sees same-frame UI events
//! and capture masks.
//!
//! ## Docking and the scene viewport
//!
//! When [`UiDockState::enabled`] is true, the dock layout reserves a rectangle
//! for the reserved `__ignit_viewport` window (or the floating viewport window)
//! and publishes the logical result in [`UiViewportRect`]. `ignit_ui_render`
//! forwards that resource to the runtime, which sets the renderer's
//! `SceneViewportRect`, the camera aspect,
//! and scene visibility. With docking disabled, the scene keeps the full-window
//! fast path. The reserved IDs and helpers are exported from [`dock`].
//!
//! [`UiDockState::set_non_dockable`] marks windows that must always float:
//! they never show the dock-lock toggle and a drop keeps them floating.
//! [`raise_window`] brings a floating window to the front programmatically,
//! for example when a menu opens a dialog.
//!
//! ## Example
//!
//! ```
//! use ignit_ui::{UiDocument, UiDocumentNode, UiLayout};
//!
//! let mut document = UiDocument::default();
//! document.roots.push(
//!     UiDocumentNode::new("hud")
//!         .layout(UiLayout::column())
//!         .text("Hello"),
//! );
//! let source = document.to_ron().unwrap();
//! assert!(source.contains("hud"));
//! ```

pub mod builder;
pub mod clipboard;
pub mod debug;
pub mod dock;
pub mod document;
pub mod draw;
pub mod events;
pub mod floating;
pub mod focus;
pub mod forest;
pub mod geometry;
pub mod id;
pub mod input;
pub mod layout;
pub mod layout_engine;
pub mod menu;
pub mod node;
pub mod notifications;
pub mod quick_menu;
pub mod style;
pub mod style_pass;
pub mod widgets;

pub use builder::{UiBuilder, UiHandle};
pub use clipboard::{UiClipboard, UiClipboardResource, UiMemoryClipboard};
pub use debug::{UiDebugSettings, UiTextStats};
pub use dock::{
    DEBUG_VIEW_ATLAS_TEXTURE, FLOATING_VIEWPORT_BODY, FLOATING_VIEWPORT_WINDOW,
    SCENE_VIEWPORT_TEXTURE, TAB_STRIP_HEIGHT, UiDockAxis, UiDockLayout, UiDockNode, UiDockRegion,
    UiDockRegions, UiDockSide, UiDockSplitter, UiDockState, UiDockTabbed, UiDockViewportPlacement,
    UiDocked, UiViewportMode, UiViewportRect, VIEWPORT_WINDOW, is_viewport_window,
    publish_floating_viewport, window_at,
};
pub use document::{
    UI_DOCUMENT_VERSION, UiDocument, UiDocumentEntry, UiDocumentNode, UiDocumentRegistry,
    despawn_document, despawn_subtree, load_document, reload_changed_documents, reload_document,
    reload_document_from_source, spawn_document, spawn_document_with_prefix, spawn_subtree,
};
pub use draw::{UiDrawCommand, UiDrawList, UiStats, build_draw_list};
pub use events::UiEvent;
pub use floating::{clamp_floating_rect, clamp_floating_window};
pub use focus::{UiDirection, UiFocusState, blur, focus_direction, focus_entity, focus_next};
pub use forest::{UiForest, UiIndex};
pub use geometry::{UiPoint, UiRect, UiSize};
pub use id::UiId;
pub use input::{
    UiFrameInput, UiHit, UiInputCapture, UiInputState, UiKey, UiModifiers, hit_test,
    process_pointer,
};
pub use layout::{
    UiAlign, UiDimension, UiDisplay, UiEdges, UiFlexDirection, UiFlexWrap, UiGap, UiGridAutoFlow,
    UiGridLine, UiGridPlacement, UiJustify, UiLayout, UiLengthPercentage, UiOverflow, UiPosition,
    UiTrack,
};
pub use layout_engine::{
    UiFallbackTextMeasure, UiLayoutEngine, UiLayoutState, UiReconcileState, UiTextMeasure,
};
pub use menu::{UiMenu, UiMenuBar, UiMenuItem};
pub use node::{
    UiAction, UiActionKind, UiComputed, UiDirty, UiFocusable, UiInteraction, UiNode, UiPaintOrder,
    UiRoot, UiScroll, UiScrollContainer, UiThemeScope, UiView,
};
pub use notifications::{
    UiNotification, UiNotificationPlacement, UiNotificationSeverity, UiNotifications,
    append_notification_commands,
};
pub use quick_menu::{
    QuickMenuRegistry, QuickMenuState, QuickSetting, QuickSettingChange, QuickSettingValue,
    filtered_indices, fuzzy_match,
};
pub use style::{
    UiBorder, UiColor, UiCorners, UiCursorIcon, UiEmbeddedTexture, UiEmbeddedTextures, UiImage,
    UiImageStyle, UiResolvedBorder, UiResolvedImage, UiResolvedShadow, UiResolvedStyle,
    UiResolvedTextStyle, UiRgba, UiShadow, UiState, UiStateStyles, UiStyle, UiStyleClass,
    UiStylePatch, UiText, UiTextAlign, UiTextStyle, UiTextWrap, UiTheme, UiThemes,
};
pub use widgets::{
    FLOATING_WINDOW_TITLE_HEIGHT, MIN_FLOATING_WINDOW_HEIGHT, MIN_FLOATING_WINDOW_WIDTH,
    UiDropdownExtras, UiGraphSeries, UiGraphStyle, UiResizeHandle, UiWidget, UiWidgetSpec,
    UiWindowOrder, append_widget_commands, raise_window, update_widgets,
};

use std::time::Instant;

use ignit_ecs::{Events, World};

/// Ensures the UI resources exist. Safe to call more than once.
pub fn init(world: &mut World) {
    if world.get_resource::<UiForest>().is_none() {
        world.insert_resource(UiForest::default());
    }
    if world.get_resource::<UiThemes>().is_none() {
        world.insert_resource(UiThemes::with_active(UiTheme::dark()));
    }
    if world.get_resource::<UiInputState>().is_none() {
        world.insert_resource(UiInputState::default());
    }
    if world.get_resource::<UiFrameInput>().is_none() {
        world.insert_resource(UiFrameInput::default());
    }
    if world.get_resource::<UiInputCapture>().is_none() {
        world.insert_resource(UiInputCapture::default());
    }
    if world.get_resource::<UiClipboardResource>().is_none() {
        world.insert_resource(UiClipboardResource::default());
    }
    if world.get_resource::<UiWindowOrder>().is_none() {
        world.insert_resource(UiWindowOrder::default());
    }
    if world.get_resource::<UiFocusState>().is_none() {
        world.insert_resource(UiFocusState::default());
    }
    if world.get_resource::<Events<UiEvent>>().is_none() {
        world.insert_resource(Events::<UiEvent>::default());
    }
    if world
        .get_resource::<std::sync::Arc<UiLayoutState>>()
        .is_none()
    {
        world.insert_resource(std::sync::Arc::new(UiLayoutState::default()));
    }
    if world.get_resource::<UiDrawList>().is_none() {
        world.insert_resource(UiDrawList::default());
    }
    if world.get_resource::<UiNotifications>().is_none() {
        world.insert_resource(UiNotifications::default());
    }
    if world.get_resource::<UiStats>().is_none() {
        world.insert_resource(UiStats::default());
    }
    if world.get_resource::<UiDebugSettings>().is_none() {
        world.insert_resource(UiDebugSettings::default());
    }
    if world.get_resource::<UiTextStats>().is_none() {
        world.insert_resource(UiTextStats::default());
    }
    if world.get_resource::<UiReconcileState>().is_none() {
        world.insert_resource(UiReconcileState::default());
    }
    if world.get_resource::<UiDocumentRegistry>().is_none() {
        world.insert_resource(UiDocumentRegistry::default());
    }
    if world.get_resource::<QuickMenuRegistry>().is_none() {
        world.insert_resource(QuickMenuRegistry::default());
    }
    if world.get_resource::<QuickMenuState>().is_none() {
        world.insert_resource(QuickMenuState::default());
    }
    dock::init(world);
}

/// Runs one UI frame: resolve styles, layout if needed, route input, update
/// focus, and rebuild the draw list.
///
/// The runtime calls this before the game schedule so game systems see the
/// same-frame [`UiInputCapture`] and [`UiEvent`] queue.
pub fn update(world: &mut World, measure: &mut dyn UiTextMeasure) -> UiStats {
    init(world);
    // UI events live for exactly one frame. Clear the previous frame before
    // hit-testing, then game systems read the events emitted by this frame.
    if let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>() {
        events.clear();
    }
    let start = Instant::now();

    let mut input = world
        .get_resource::<UiInputState>()
        .map(|input| (*input).clone())
        .unwrap_or_default();
    dock::interact(world, &input);
    dock::apply(world);

    let style_start = Instant::now();
    let style_nodes = style_pass::resolve_styles(world);
    let style_ms = style_start.elapsed().as_secs_f32() * 1000.0;

    let layout_start = Instant::now();
    let layout_state = world
        .get_resource::<std::sync::Arc<UiLayoutState>>()
        .map(|state| std::sync::Arc::clone(&state));
    let layout_ran = layout_state
        .map(|layout| layout.compute(world, measure))
        .unwrap_or(false);
    let layout_ms = layout_start.elapsed().as_secs_f32() * 1000.0;

    let mut capture = UiInputCapture::default();
    let hit = process_pointer(world, &mut input, &mut capture);

    let mut focused = world
        .get_resource::<UiFocusState>()
        .and_then(|state| state.focused);
    if focused.is_some_and(|entity| {
        world
            .get_component_store::<crate::node::UiComputed>()
            .and_then(|store| store.get_component(entity.index).copied())
            .is_none_or(|computed| !computed.visible)
    }) {
        focus::blur(world);
        focused = None;
    }

    if input.key_pressed(UiKey::Tab) {
        focus::focus_next(world, input.modifiers.shift);
        capture.keyboard = true;
    }
    // Arrows belong to a focused text field; only use them for spatial focus
    // navigation when no editable field owns the keyboard.
    let text_edit = focused.and_then(|entity| {
        world
            .get_component_store::<widgets::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .and_then(|widget| match &widget.spec {
                        widgets::UiWidgetSpec::TextBox { multiline, .. } => Some(*multiline),
                        _ => None,
                    })
            })
    });
    let editing = text_edit.is_some();
    let multiline_edit = text_edit.unwrap_or(false);
    if !editing {
        for (key, direction) in [
            (UiKey::ArrowLeft, UiDirection::Left),
            (UiKey::ArrowRight, UiDirection::Right),
            (UiKey::ArrowUp, UiDirection::Up),
            (UiKey::ArrowDown, UiDirection::Down),
        ] {
            if input.key_pressed(key) {
                focus::focus_direction(world, direction);
                capture.keyboard = true;
            }
        }
    }
    if input.key_pressed(UiKey::Escape) {
        focus::blur(world);
        capture.keyboard = true;
    }
    if input.key_pressed(UiKey::Enter) {
        if !multiline_edit
            && let Some(entity) = focused
            && let Some(id) = world.get_component_store::<UiNode>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|node| node.id.clone())
            })
        {
            let value = world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
                .unwrap_or_default();
            if let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>() {
                events.send(UiEvent::Submit { entity, id, value });
            }
        }
        capture.keyboard = true;
    }

    if let Some(_entity) = focused {
        capture.keyboard = true;
        // Only an actual text field owns text input. Buttons and labels can
        // receive focus from a click, but they must not mask game hotkeys.
        capture.text = editing;
    }
    if hit.is_some() {
        capture.pointer = true;
    }

    widgets::update_widgets(world, &input, measure);

    // Resize affordances sit outside node styles: dock splitters and the edge
    // or corner handles of free-floating windows. A floating window claims
    // every press inside its bounds, so dock splitters only show through
    // elsewhere. Active drags win over hover.
    let resize_cursor = widgets::active_resize_cursor(world)
        .or_else(|| dock::active_splitter_cursor(world))
        .or_else(|| {
            if widgets::free_floating_at(world, input.pointer).is_some() {
                widgets::hover_resize_cursor(world, input.pointer)
            } else {
                dock::hover_splitter_cursor(world, input.pointer)
                    .or_else(|| widgets::hover_resize_cursor(world, input.pointer))
            }
        });
    if let Some(cursor) = resize_cursor {
        capture.cursor = Some(cursor);
    }

    dock::sync_active_from_strips(world);
    world.insert_resource(UiFrameInput(input.clone()));
    input.end_frame();
    world.insert_resource(input);
    world.insert_resource(capture);

    let draw_start = Instant::now();
    let mut draw = world
        .get_resource::<UiDrawList>()
        .map(|list| list.clone())
        .unwrap_or_default();
    draw::build_draw_list(world, &mut draw);
    widgets::append_widget_commands(world, &mut draw);
    draw::append_scrollbar_commands(world, &mut draw);
    draw.sort_by_z(world);
    // Screen-space toasts paint above every root, so they are appended after
    // the z sort instead of taking part in it.
    notifications::append_notification_commands(world, measure, &mut draw);
    let draw_ms = draw_start.elapsed().as_secs_f32() * 1000.0;
    let commands = draw.command_count();
    world.insert_resource(draw);

    let stats = UiStats {
        nodes: world
            .get_component_store::<UiNode>()
            .map(|store| store.components.len())
            .unwrap_or(0),
        roots: world
            .get_resource::<UiForest>()
            .map(|forest| forest.roots().len())
            .unwrap_or(0),
        draw_commands: commands,
        layout_ms: if layout_ran { layout_ms } else { 0.0 },
        style_ms,
    };
    world.insert_resource(stats);
    let _ = (style_nodes, draw_ms, start);
    stats
}

/// Moves a UI node under another node.
///
/// Editors use this to keep overlay nodes inside a floating viewport while the
/// viewport is detached from the dock tree. A missing target leaves the node
/// where it is.
pub fn reparent(world: &mut World, id: &UiId, parent: &UiId) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
    else {
        return;
    };
    let Some(new_parent) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(parent))
    else {
        return;
    };
    let old_parent = world.get_component_store::<UiNode>().and_then(|store| {
        store
            .get_component(entity.index)
            .and_then(|node| node.parent)
    });
    if old_parent == Some(new_parent) {
        return;
    }
    if let Some(store) = world.get_component_store_mut::<UiNode>() {
        let store = store.get_mut_store();
        if let Some(old) = old_parent
            && let Some(parent) = store.get_component_mut(old.index)
        {
            parent.children.retain(|child| *child != entity);
        }
        if let Some(node) = store.get_component_mut(entity.index) {
            node.parent = Some(new_parent);
        }
        if let Some(parent) = store.get_component_mut(new_parent.index)
            && !parent.children.contains(&entity)
        {
            parent.children.push(entity);
        }
    }
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        store.attach(entity.index, UiDirty::LAYOUT | UiDirty::PAINT);
    }
}
