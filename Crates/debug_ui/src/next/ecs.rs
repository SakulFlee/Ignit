//! ECS panel.
//!
//! Lists entities under a filter and inspects the selected entity's
//! components. Editable fields use the shared `EditableFields` registry, the
//! field message buffers and the apply path.

use std::any::TypeId;

use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{ModelInstances, model_instance_field_id};
use ignit_ui::{
    UiAction, UiColor, UiDimension, UiDocumentNode, UiEdges, UiEvent, UiFocusState, UiLayout,
    UiStyle, UiTextStyle, UiTextWrap, UiWidget, UiWidgetSpec,
};

use crate::editable::{EditableFieldKind, display_for, editable_fields_ops, is_editable};
use crate::panels::edit::{FieldKey, short_type_name};
use crate::state::{DebugMessage, DebugUiState, PanelId, VALUE_PREVIEW_CHARS};

pub(super) const WINDOW_ID: &str = "debug_ecs_window";
const FILTER_ID: &str = "debug_ecs_filter";
const STATUS_ID: &str = "debug_ecs_status";
const SELECTED_ID: &str = "debug_ecs_selected";
const DESPAWN_ID: &str = "debug_ecs_despawn";
const ADD_INSTANCE_ID: &str = "debug_ecs_add_instance";
const ROW_PREFIX: &str = "debug_ecs_entity_";
const DETAIL_PREFIX: &str = "debug_ecs_detail_";
const DETAIL_LABEL_PREFIX: &str = "debug_ecs_detail_label_";
const DETAIL_INPUT_ROW_PREFIX: &str = "debug_ecs_detail_input_row_";
const FIELD_PREFIX: &str = "debug_ecs_field_";
const OPTION_PREFIX: &str = "debug_ecs_option_";
const STEP_DOWN_PREFIX: &str = "debug_ecs_step_down_";
const STEP_UP_PREFIX: &str = "debug_ecs_step_up_";
const APPLY_PREFIX: &str = "debug_ecs_apply_";
const REMOVE_PREFIX: &str = "debug_ecs_remove_";
const EXPAND_PREFIX: &str = "debug_ecs_expand_";

/// Fixed number of entity rows built once and reused by refreshing their text.
const ENTITY_ROWS: usize = 48;
/// Fixed number of component/field rows for the selected entity.
///
/// The selected entity can hold dozens of editable fields; the list scrolls
/// instead of rebuilding an unbounded widget tree every refresh.
const DETAIL_ROWS: usize = 64;
/// How many entities the filter may inspect per refresh.
///
/// A world with hundreds of thousands of entities would otherwise stall the
/// UI thread formatting labels and walking component stores every refresh.
const MAX_SCANNED_ENTITIES: usize = 2_000;
/// Character budget when the user expands a read-only component preview.
const EXPANDED_PREVIEW_CHARS: usize = 16_384;

pub(super) fn build() -> UiDocumentNode {
    let left = UiDocumentNode::new("debug_ecs_left")
        .layout(
            UiLayout::column()
                .width(300.0)
                .height_full()
                .gap(4.0)
                .shrink(0.0),
        )
        .child(filter_row())
        .child(
            UiDocumentNode::new(STATUS_ID)
                .layout(UiLayout::default().width_full().height(20.0).shrink(0.0))
                .text("0 entities")
                .style(small_style()),
        )
        .child(entity_list());

    let right = UiDocumentNode::new("debug_ecs_right")
        .layout(UiLayout {
            flex_grow: 1.0,
            min_width: UiDimension::Length(0.0),
            ..UiLayout::column().height_full().gap(4.0)
        })
        .child(selected_section())
        .child(detail_list())
        .child(selected_footer());

    let content = UiDocumentNode::new("debug_ecs_body")
        .layout(
            UiLayout::row()
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(10.0),
                    right: UiDimension::Length(10.0),
                    top: UiDimension::Length(34.0),
                    bottom: UiDimension::Length(10.0),
                })
                .gap(8.0),
        )
        .child(left)
        .child(right);

    UiDocumentNode::new(WINDOW_ID)
        .layout(
            UiLayout::column()
                .width(720.0)
                .height(450.0)
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(520.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(250.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: "ECS".into(),
            open: true,
        })
        .style(UiStyle::default().class("panel"))
        .child(content)
}

fn filter_row() -> UiDocumentNode {
    UiDocumentNode::new("debug_ecs_filter_row")
        .layout(
            UiLayout::row()
                .width_full()
                .height(24.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(FILTER_ID)
                .layout(
                    UiLayout {
                        flex_grow: 1.0,
                        height: UiDimension::Length(24.0),
                        ..Default::default()
                    }
                    .padding_edges(UiEdges {
                        left: ignit_ui::UiLengthPercentage::Length(6.0),
                        right: ignit_ui::UiLengthPercentage::Length(6.0),
                        top: ignit_ui::UiLengthPercentage::Zero,
                        bottom: ignit_ui::UiLengthPercentage::Zero,
                    }),
                )
                .widget(UiWidgetSpec::TextBox {
                    value: String::new(),
                    placeholder: "filter (ID, label or component)".into(),
                    multiline: false,
                    numeric: false,
                    drag_step: None,
                    drag_min: None,
                    drag_max: None,
                    drag_integer: false,
                    read_only: false,
                })
                .focusable()
                .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new("debug_ecs_filter_clear")
                .layout(
                    UiLayout::row()
                        .size(48.0, 24.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .widget(UiWidgetSpec::Button {
                    label: "Clear".into(),
                })
                .action(UiAction::new("debug_ecs_filter_clear"))
                .focusable()
                .style(UiStyle::default().class("panel"))
                .child(
                    UiDocumentNode::new("debug_ecs_filter_clear_label")
                        .text("Clear")
                        .style(field_button_label_style()),
                ),
        )
}

fn entity_list() -> UiDocumentNode {
    let mut list = UiDocumentNode::new("debug_ecs_entity_scroll").layout(UiLayout {
        flex_grow: 1.0,
        min_height: UiDimension::Length(0.0),
        ..UiLayout::column().width_full().gap(2.0)
    });
    list = list.scroll();

    for index in 0..ENTITY_ROWS {
        list = list.child(
            UiDocumentNode::new(format!("{ROW_PREFIX}{index}"))
                .layout(
                    UiLayout::default()
                        .width_full()
                        .height(20.0)
                        .padding_edges(ignit_ui::UiEdges {
                            left: ignit_ui::UiLengthPercentage::Length(6.0),
                            right: ignit_ui::UiLengthPercentage::Length(6.0),
                            top: ignit_ui::UiLengthPercentage::Zero,
                            bottom: ignit_ui::UiLengthPercentage::Zero,
                        })
                        .shrink(0.0),
                )
                .widget(UiWidgetSpec::Button {
                    label: String::new(),
                })
                .action(UiAction::new(format!("{ROW_PREFIX}{index}")))
                .focusable()
                .style(row_style(false, false)),
        );
    }

    list
}

fn selected_section() -> UiDocumentNode {
    UiDocumentNode::new("debug_ecs_selected_row")
        .layout(
            UiLayout::row()
                .width_full()
                .height(26.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(SELECTED_ID)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    min_width: UiDimension::Length(0.0),
                    ..Default::default()
                })
                .text("No entity selected")
                .style(small_style()),
        )
        .child(
            UiDocumentNode::new(ADD_INSTANCE_ID)
                .layout(
                    UiLayout::row()
                        .size(88.0, 20.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .widget(UiWidgetSpec::Button {
                    label: "+ instance".into(),
                })
                .action(UiAction::new(ADD_INSTANCE_ID))
                .focusable()
                .style(field_button_style(false))
                .child(
                    UiDocumentNode::new("debug_ecs_add_instance_label")
                        .text("+ instance")
                        .style(field_button_label_style()),
                ),
        )
}

fn selected_footer() -> UiDocumentNode {
    UiDocumentNode::new("debug_ecs_footer")
        .layout(
            UiLayout::row()
                .width_full()
                .height(24.0)
                .gap(4.0)
                .justify(ignit_ui::UiJustify::End)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(DESPAWN_ID)
                .layout(
                    UiLayout::row()
                        .size(72.0, 20.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .widget(UiWidgetSpec::Button {
                    label: "Despawn".into(),
                })
                .action(UiAction::new(DESPAWN_ID))
                .focusable()
                .style(field_button_style(false))
                .child(
                    UiDocumentNode::new("debug_ecs_despawn_label")
                        .text("Despawn")
                        .style(field_button_label_style()),
                ),
        )
}

fn detail_list() -> UiDocumentNode {
    let mut list = UiDocumentNode::new("debug_ecs_detail_scroll").layout(UiLayout {
        flex_grow: 1.0,
        min_width: UiDimension::Length(0.0),
        min_height: UiDimension::Length(0.0),
        ..UiLayout::column().width_full().gap(2.0)
    });
    list = list.scroll();

    for index in 0..DETAIL_ROWS {
        let label_id = format!("{DETAIL_LABEL_PREFIX}{index}");
        let input_id = format!("{FIELD_PREFIX}{index}");
        let option_id = format!("{OPTION_PREFIX}{index}");
        let step_down_id = format!("{STEP_DOWN_PREFIX}{index}");
        let step_up_id = format!("{STEP_UP_PREFIX}{index}");
        let apply_id = format!("{APPLY_PREFIX}{index}");
        let remove_id = format!("{REMOVE_PREFIX}{index}");
        let input_row_id = format!("{DETAIL_INPUT_ROW_PREFIX}{index}");

        list = list.child(
            UiDocumentNode::new(format!("{DETAIL_PREFIX}{index}"))
                .layout(UiLayout {
                    min_width: UiDimension::Length(0.0),
                    ..UiLayout::column()
                        .width_full()
                        .gap(2.0)
                        .padding_edges(UiEdges {
                            left: ignit_ui::UiLengthPercentage::Zero,
                            right: ignit_ui::UiLengthPercentage::Zero,
                            top: ignit_ui::UiLengthPercentage::Zero,
                            bottom: ignit_ui::UiLengthPercentage::Length(8.0),
                        })
                        .shrink(0.0)
                })
                .style(detail_row_style(false))
                .child(
                    UiDocumentNode::new(label_id)
                        .layout(UiLayout {
                            width: UiDimension::Percent(100.0),
                            min_width: UiDimension::Length(0.0),
                            min_height: UiDimension::Length(14.0),
                            flex_shrink: 0.0,
                            ..Default::default()
                        })
                        .text("")
                        .action(UiAction::new(format!("{EXPAND_PREFIX}{index}")))
                        .style(field_label_style()),
                )
                .child(
                    UiDocumentNode::new(input_row_id)
                        .layout(UiLayout {
                            min_width: UiDimension::Length(0.0),
                            ..UiLayout::row().width_full().gap(4.0).shrink(0.0)
                        })
                        .style(UiStyle::default().visible(false))
                        .child(
                            UiDocumentNode::new(input_id)
                                .layout(
                                    UiLayout {
                                        flex_grow: 1.0,
                                        min_width: UiDimension::Length(0.0),
                                        height: UiDimension::Length(24.0),
                                        ..Default::default()
                                    }
                                    .padding_edges(UiEdges {
                                        left: ignit_ui::UiLengthPercentage::Length(6.0),
                                        right: ignit_ui::UiLengthPercentage::Length(4.0),
                                        top: ignit_ui::UiLengthPercentage::Zero,
                                        bottom: ignit_ui::UiLengthPercentage::Zero,
                                    }),
                                )
                                .widget(UiWidgetSpec::TextBox {
                                    value: String::new(),
                                    placeholder: "value".into(),
                                    multiline: false,
                                    numeric: true,
                                    drag_step: None,
                                    drag_min: None,
                                    drag_max: None,
                                    drag_integer: false,
                                    read_only: false,
                                })
                                .focusable()
                                .style(field_input_style()),
                        )
                        .child(
                            UiDocumentNode::new(option_id)
                                .layout(UiLayout {
                                    flex_grow: 1.0,
                                    min_width: UiDimension::Length(0.0),
                                    height: UiDimension::Length(28.0),
                                    ..Default::default()
                                })
                                .widget(UiWidgetSpec::Dropdown {
                                    options: Vec::new(),
                                    selected: 0,
                                    open: false,
                                })
                                .focusable()
                                .style(
                                    UiStyle::default()
                                        .class("panel")
                                        .visible(false)
                                        .padding_text(UiTextStyle {
                                            size: 12.0,
                                            wrap: UiTextWrap::NoWrap,
                                            ..Default::default()
                                        }),
                                ),
                        )
                        .child(
                            UiDocumentNode::new(step_down_id)
                                .layout(
                                    UiLayout::row()
                                        .size(18.0, 20.0)
                                        .justify(ignit_ui::UiJustify::Center)
                                        .align_items(ignit_ui::UiAlign::Center),
                                )
                                .widget(UiWidgetSpec::Button { label: "-".into() })
                                .action(UiAction::new(format!("{STEP_DOWN_PREFIX}{index}")))
                                .focusable()
                                .style(field_button_style(false))
                                .child(
                                    UiDocumentNode::new(format!("{STEP_DOWN_PREFIX}{index}_label"))
                                        .text("-")
                                        .style(field_button_label_style()),
                                ),
                        )
                        .child(
                            UiDocumentNode::new(step_up_id)
                                .layout(
                                    UiLayout::row()
                                        .size(18.0, 20.0)
                                        .justify(ignit_ui::UiJustify::Center)
                                        .align_items(ignit_ui::UiAlign::Center),
                                )
                                .widget(UiWidgetSpec::Button { label: "+".into() })
                                .action(UiAction::new(format!("{STEP_UP_PREFIX}{index}")))
                                .focusable()
                                .style(field_button_style(false))
                                .child(
                                    UiDocumentNode::new(format!("{STEP_UP_PREFIX}{index}_label"))
                                        .text("+")
                                        .style(field_button_label_style()),
                                ),
                        )
                        .child(
                            UiDocumentNode::new(apply_id)
                                .layout(
                                    UiLayout::row()
                                        .size(34.0, 20.0)
                                        .justify(ignit_ui::UiJustify::Center)
                                        .align_items(ignit_ui::UiAlign::Center),
                                )
                                .widget(UiWidgetSpec::Button {
                                    label: "set".into(),
                                })
                                .action(UiAction::new(format!("{APPLY_PREFIX}{index}")))
                                .focusable()
                                .style(field_button_style(true))
                                .child(
                                    UiDocumentNode::new(format!("{APPLY_PREFIX}{index}_label"))
                                        .text("set")
                                        .style(field_button_label_style()),
                                ),
                        )
                        .child(
                            UiDocumentNode::new(remove_id)
                                .layout(
                                    UiLayout::row()
                                        .size(20.0, 20.0)
                                        .justify(ignit_ui::UiJustify::Center)
                                        .align_items(ignit_ui::UiAlign::Center),
                                )
                                .widget(UiWidgetSpec::Button { label: "×".into() })
                                .action(UiAction::new(format!("{REMOVE_PREFIX}{index}")))
                                .focusable()
                                .style(field_button_style(false))
                                .child(
                                    UiDocumentNode::new(format!("{REMOVE_PREFIX}{index}_label"))
                                        .text("×")
                                        .style(field_button_label_style()),
                                ),
                        ),
                ),
        );
    }

    list
}

fn entity_summary(world: &World, entity: &Entity) -> String {
    if let Some(label) = crate::panels::entity_label(world, entity) {
        return label;
    }
    let mut kinds: Vec<String> = world
        .entity_components(entity)
        .into_iter()
        .map(|(_, name)| short_type_name(name))
        .take(3)
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.is_empty() {
        "Entity".to_string()
    } else {
        kinds.join(" · ")
    }
}

fn row_style(visible: bool, selected: bool) -> UiStyle {
    let style = UiStyle::default()
        .radius(4.0)
        .padding_text(UiTextStyle {
            size: 12.0,
            color: if selected {
                UiColor::token("accent")
            } else {
                UiColor::token("text")
            },
            wrap: UiTextWrap::NoWrap,
            ..Default::default()
        })
        .visible(visible);

    if selected {
        style.background(UiColor::Rgba([0.16, 0.32, 0.52, 0.55]))
    } else {
        style
    }
}

fn detail_row_style(visible: bool) -> UiStyle {
    UiStyle::default().visible(visible)
}

fn field_label_style() -> UiStyle {
    UiStyle::default().padding_text(UiTextStyle {
        size: 12.0,
        color: UiColor::token("text_muted"),
        wrap: UiTextWrap::Glyph,
        ..Default::default()
    })
}

fn field_input_style() -> UiStyle {
    UiStyle::default().class("panel").padding_text(UiTextStyle {
        size: 12.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    })
}

fn field_button_style(visible: bool) -> UiStyle {
    UiStyle::default()
        .class("panel")
        .visible(visible)
        .padding_text(UiTextStyle {
            size: 12.0,
            wrap: UiTextWrap::NoWrap,
            ..Default::default()
        })
}

fn field_button_label_style() -> UiStyle {
    UiStyle::default().padding_text(UiTextStyle {
        size: 12.0,
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    })
}

fn small_style() -> UiStyle {
    UiStyle::default().padding_text(UiTextStyle {
        size: 12.0,
        color: UiColor::token("text_muted"),
        wrap: UiTextWrap::NoWrap,
        ..Default::default()
    })
}

pub(super) fn handle_event(world: &mut World, event: &UiEvent) -> bool {
    match event {
        UiEvent::ValueChanged { id, value, .. } => {
            if id.as_str() == FILTER_ID {
                crate::handle_debug_message_world(DebugMessage::SetFilter(value.clone()), world);
                return true;
            }
            if let Some(index) = row_index(id.as_str(), OPTION_PREFIX) {
                if let Some(detail) = selected_detail(world, index)
                    && let Some(options) = field_options(detail.kind)
                    && let Some(option) = value
                        .parse::<usize>()
                        .ok()
                        .and_then(|selected| options.get(selected))
                    && let Some(key) = detail.key
                {
                    crate::handle_debug_message_world(
                        DebugMessage::EditField(key.clone(), (*option).to_string()),
                        world,
                    );
                    crate::handle_debug_message_world(DebugMessage::ApplyField(key), world);
                }
                return true;
            }
            if let Some(index) = row_index(id.as_str(), FIELD_PREFIX) {
                if let Some(key) = selected_detail(world, index).and_then(|detail| detail.key) {
                    crate::handle_debug_message_world(
                        DebugMessage::EditField(key, value.clone()),
                        world,
                    );
                }
                return true;
            }
            false
        }
        UiEvent::Action { action, .. } => {
            let name = action.name.as_str();
            if name == "debug_ecs_hide" {
                crate::handle_debug_message_world(DebugMessage::HideNextPanel(PanelId::Ecs), world);
                return true;
            }
            if name == "debug_ecs_filter_clear" {
                crate::handle_debug_message_world(DebugMessage::SetFilter(String::new()), world);
                return true;
            }
            if name == DESPAWN_ID {
                let selected = world
                    .get_resource::<DebugUiState>()
                    .and_then(|state| state.selected);
                if let Some(entity) = selected {
                    crate::handle_debug_message_world(DebugMessage::DespawnEntity(entity), world);
                }
                return true;
            }
            if name == ADD_INSTANCE_ID {
                let selected = world
                    .get_resource::<DebugUiState>()
                    .and_then(|state| state.selected)
                    .filter(|entity| world.is_valid(entity));
                if let Some(entity) = selected {
                    crate::handle_debug_message_world(
                        DebugMessage::AddModelInstance(entity),
                        world,
                    );
                }
                return true;
            }
            let step = row_index(name, STEP_DOWN_PREFIX)
                .map(|index| (index, -1.0))
                .or_else(|| row_index(name, STEP_UP_PREFIX).map(|index| (index, 1.0)));
            if let Some((index, direction)) = step {
                let Some(detail) = selected_detail(world, index) else {
                    return true;
                };
                if !matches!(detail.kind, EditableFieldKind::Number) {
                    return true;
                }
                let Some(key) = detail.key else {
                    return true;
                };
                let current = world.get_resource::<DebugUiState>().map_or_else(
                    || detail.value.clone(),
                    |state| state.field_buffer(&key, &detail.value),
                );
                let Ok(value) = current.trim().parse::<f32>() else {
                    return true;
                };
                let next = value + direction * step_for(value);
                crate::handle_debug_message_world(
                    DebugMessage::EditField(key.clone(), stepped_text(next)),
                    world,
                );
                crate::handle_debug_message_world(DebugMessage::ApplyField(key), world);
                return true;
            }
            if let Some(index) = row_index(name, EXPAND_PREFIX) {
                let entity = world
                    .get_resource::<DebugUiState>()
                    .and_then(|state| state.selected)
                    .filter(|entity| world.is_valid(entity));
                let type_id = selected_detail(world, index).and_then(|detail| detail.type_id);
                if let (Some(entity), Some(type_id)) = (entity, type_id)
                    && let Some(mut state) = world.get_resource_mut::<DebugUiState>()
                {
                    let key = (entity, type_id);
                    if !state.expanded_details.remove(&key) {
                        state.expanded_details.insert(key);
                    }
                    state.dirty = true;
                }
                return true;
            }
            if let Some(index) = row_index(name, APPLY_PREFIX) {
                if let Some(key) = selected_detail(world, index).and_then(|detail| detail.key) {
                    crate::handle_debug_message_world(DebugMessage::ApplyField(key), world);
                }
                return true;
            }
            if let Some(index) = row_index(name, REMOVE_PREFIX) {
                if let Some(detail) = selected_detail(world, index)
                    && detail.remove_instance
                    && let Some(key) = detail.key
                    && let Some(ulid) = model_instance_ulid(world, key.entity, &key.field)
                {
                    crate::handle_debug_message_world(
                        DebugMessage::RemoveModelInstance {
                            entity: key.entity,
                            ulid,
                        },
                        world,
                    );
                }
                return true;
            }
            // Row actions are a fixed `debug_ecs_entity_{row}` name; the row is
            // mapped back to an entity by replaying the same filter the refresh
            // used. Nothing can change between the frame that drew the row and
            // the click that follows it.
            if let Some(index) = row_index(name, ROW_PREFIX) {
                let filter = world
                    .get_resource::<DebugUiState>()
                    .map(|state| state.filter.clone())
                    .unwrap_or_default();
                let entities = matching_entities(world, &filter);
                if let Some(entity) = entities.get(index).copied() {
                    let already_selected = world
                        .get_resource::<DebugUiState>()
                        .is_some_and(|state| state.selected == Some(entity));
                    let target = if already_selected { None } else { Some(entity) };
                    crate::handle_debug_message_world(DebugMessage::SelectEntity(target), world);
                }
                return true;
            }
            false
        }
        _ => false,
    }
}

pub(super) fn refresh(world: &mut World) {
    let (filter, selected, open) = world.get_resource::<DebugUiState>().map_or_else(
        || (String::new(), None, false),
        |state| {
            (
                state.filter.clone(),
                state.selected,
                state.is_next_panel_visible(PanelId::Ecs),
            )
        },
    );

    let entities = matching_entities(world, &filter);
    let total = world.entity_count();
    let scanned = total.min(MAX_SCANNED_ENTITIES);

    for index in 0..ENTITY_ROWS {
        let id = format!("{ROW_PREFIX}{index}");
        let Some(row) = find(world, &id) else {
            continue;
        };
        match entities.get(index).copied() {
            Some(entity) => {
                let label = entity_summary(world, &entity);
                let label = format!("#{}  {label}", entity.index);
                let text = if selected == Some(entity) {
                    format!("* {label}")
                } else {
                    label
                };
                super::set_text(world, &id, text);
                set_row_style(world, row, true, selected == Some(entity));
            }
            None => set_row_style(world, row, false, false),
        }
    }

    let selected_valid = selected.filter(|entity| world.is_valid(entity));
    let selected_label = selected_valid.map_or_else(
        || "No entity selected".to_string(),
        |entity| {
            let label = entity_summary(world, &entity);
            format!("#{}  {label}", entity.index)
        },
    );
    super::set_text(world, SELECTED_ID, selected_label);

    let details = selected_valid
        .map(|entity| detail_fields(world, &entity))
        .unwrap_or_default();

    for index in 0..DETAIL_ROWS {
        let row_id = format!("{DETAIL_PREFIX}{index}");
        let Some(row) = find(world, &row_id) else {
            continue;
        };
        let Some(detail) = details.get(index) else {
            set_style(world, row, detail_row_style(false));
            continue;
        };

        set_style(world, row, detail_row_style(true));
        let label_id = format!("{DETAIL_LABEL_PREFIX}{index}");
        super::set_text(world, &label_id, detail.label.clone());

        let options = field_options(detail.kind);
        let is_options = options.is_some();
        let is_numeric = matches!(
            detail.kind,
            EditableFieldKind::Number | EditableFieldKind::Numbers
        );
        let has_steps = matches!(detail.kind, EditableFieldKind::Number);
        let input_row_visible = detail.editable;
        set_visible_by_id(
            world,
            &format!("{DETAIL_INPUT_ROW_PREFIX}{index}"),
            input_row_visible,
        );
        set_visible_by_id(
            world,
            &format!("{FIELD_PREFIX}{index}"),
            detail.editable && !is_options,
        );
        set_visible_by_id(
            world,
            &format!("{OPTION_PREFIX}{index}"),
            detail.editable && is_options,
        );
        set_visible_by_id(
            world,
            &format!("{STEP_DOWN_PREFIX}{index}"),
            detail.editable && has_steps,
        );
        set_visible_by_id(
            world,
            &format!("{STEP_UP_PREFIX}{index}"),
            detail.editable && has_steps,
        );
        set_visible_by_id(
            world,
            &format!("{APPLY_PREFIX}{index}"),
            detail.editable && !is_options,
        );
        set_visible_by_id(
            world,
            &format!("{REMOVE_PREFIX}{index}"),
            detail.remove_instance,
        );
        set_visible_by_id(
            world,
            &format!("{REMOVE_PREFIX}{index}"),
            detail.remove_instance,
        );

        if detail.editable
            && let Some(key) = detail.key.as_ref()
        {
            let buffer = world.get_resource::<DebugUiState>().map_or_else(
                || detail.value.clone(),
                |state| state.field_buffer(key, &detail.value),
            );
            if let Some(options) = options {
                let selected = options
                    .iter()
                    .position(|option| option.eq_ignore_ascii_case(detail.value.trim()))
                    .unwrap_or(0);
                set_dropdown(world, &format!("{OPTION_PREFIX}{index}"), options, selected);
            } else {
                set_text_box_numeric(world, &format!("{FIELD_PREFIX}{index}"), is_numeric);
                set_text_box_value(world, &format!("{FIELD_PREFIX}{index}"), &buffer);
            }
        }
    }

    let has_model_instances = selected_valid
        .is_some_and(|entity| world.entity_has_component(TypeId::of::<ModelInstances>(), &entity));
    set_visible_by_id(world, ADD_INSTANCE_ID, has_model_instances);

    let matched = entities.len();
    let shown = matched.min(ENTITY_ROWS);
    let mut status = format!("{shown} of {matched} matching | {total} entities");
    if total > scanned {
        status.push_str(" | scan capped");
    }
    super::set_text(world, STATUS_ID, status);

    set_despawn_visible(world, selected_valid.is_some());
    sync_filter(world, &filter);

    if let Some(window) = find(world, WINDOW_ID) {
        super::set_panel_open(world, window, open);
    }
}

/// One visible row in the selected entity's component/field list.
#[derive(Clone)]
struct DetailField {
    key: Option<FieldKey>,
    type_id: Option<TypeId>,
    label: String,
    value: String,
    kind: EditableFieldKind,
    editable: bool,
    remove_instance: bool,
}

/// Flattens the selected entity's editable component fields into bounded rows.
///
/// Engine components expose individual fields through `EditableFields`; other
/// components fall back to one row holding a truncated `Debug` preview. The
/// panel draws at most [`DETAIL_ROWS`] rows, so longer component lists are
/// scrolled rather than materialised in full.
fn detail_fields(world: &World, entity: &Entity) -> Vec<DetailField> {
    let mut rows = Vec::new();

    for (type_id, name) in world.entity_components(entity) {
        if rows.len() >= DETAIL_ROWS {
            break;
        }

        if let Some(ops) = editable_fields_ops(type_id) {
            let fields = world
                .component_debug(type_id, entity)
                .map(|handle| (ops.fields)(handle.as_any()))
                .unwrap_or_default();

            if fields.is_empty() {
                rows.push(read_only_detail(world, entity, type_id, name));
                continue;
            }

            for field in fields {
                if rows.len() >= DETAIL_ROWS {
                    break;
                }
                let remove_instance =
                    type_id == TypeId::of::<ModelInstances>() && field.id.ends_with("/position");
                rows.push(DetailField {
                    key: Some(FieldKey::new(*entity, type_id, field.id)),
                    type_id: Some(type_id),
                    label: format!("{} · {}", short_type_name(name), field.label),
                    value: field.value,
                    kind: field.kind,
                    editable: true,
                    remove_instance,
                });
            }
        } else if is_editable(type_id) {
            let value = world
                .component_debug(type_id, entity)
                .and_then(|handle| display_for(type_id, handle.as_any()));
            match value {
                Some(value) => rows.push(DetailField {
                    key: Some(FieldKey::new(*entity, type_id, String::new())),
                    type_id: Some(type_id),
                    label: short_type_name(name),
                    value,
                    kind: EditableFieldKind::Text,
                    editable: true,
                    remove_instance: false,
                }),
                None => rows.push(read_only_detail(world, entity, type_id, name)),
            }
        } else {
            rows.push(read_only_detail(world, entity, type_id, name));
        }
    }

    rows
}

fn read_only_detail(
    world: &World,
    entity: &Entity,
    type_id: TypeId,
    name: &'static str,
) -> DetailField {
    let expanded = world
        .get_resource::<DebugUiState>()
        .is_some_and(|state| state.expanded_details.contains(&(*entity, type_id)));
    let budget = if expanded {
        EXPANDED_PREVIEW_CHARS
    } else {
        VALUE_PREVIEW_CHARS
    };
    let raw = world
        .component_debug_preview(type_id, entity, budget)
        .unwrap_or_else(|| "<unavailable>".to_string());
    let truncated = raw.ends_with('…');
    let value = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let expandable = truncated || expanded;
    let marker = if expandable {
        if expanded { "  [-]" } else { "  [+]" }
    } else {
        ""
    };
    DetailField {
        key: None,
        type_id: Some(type_id),
        label: format!("{}\n{value}{marker}", short_type_name(name)),
        value,
        kind: EditableFieldKind::Text,
        editable: false,
        remove_instance: false,
    }
}

/// Replays the row mapping used by the refresh, so events do not need a
/// separate persistent index.
fn selected_detail(world: &World, index: usize) -> Option<DetailField> {
    let entity = world
        .get_resource::<DebugUiState>()
        .and_then(|state| state.selected)
        .filter(|entity| world.is_valid(entity))?;
    detail_fields(world, &entity).into_iter().nth(index)
}

/// The fixed choices for a dropdown-style field, if it has any.
fn field_options(kind: EditableFieldKind) -> Option<&'static [&'static str]> {
    match kind {
        EditableFieldKind::Boolean => Some(&["false", "true"]),
        EditableFieldKind::Options(options) => Some(options),
        EditableFieldKind::Text | EditableFieldKind::Number | EditableFieldKind::Numbers => None,
    }
}

/// Mirrors the field's allowed options into a dropdown without disturbing an
/// open popup.
fn set_dropdown(world: &mut World, id: &str, options: &'static [&'static str], selected: usize) {
    let Some(entity) = find(world, id) else {
        return;
    };

    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::Dropdown {
            options: current,
            selected: current_selected,
            ..
        } = &mut widget.spec
    {
        let next = options
            .iter()
            .map(|option| (*option).to_string())
            .collect::<Vec<_>>();
        if *current != next {
            *current = next;
            changed = true;
        }
        if *current_selected != selected {
            *current_selected = selected;
            changed = true;
        }
    }
    if changed {
        super::mark_dirty(
            world,
            entity,
            ignit_ui::UiDirty::LAYOUT | ignit_ui::UiDirty::PAINT,
        );
    }
}

/// A sensible step for a numeric field based on its current magnitude.
fn step_for(value: f32) -> f32 {
    let magnitude = value.abs();
    if magnitude >= 1000.0 {
        100.0
    } else if magnitude >= 100.0 {
        10.0
    } else if magnitude >= 10.0 {
        1.0
    } else {
        0.1
    }
}

fn stepped_text(value: f32) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn row_index(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)?.parse().ok()
}

fn model_instance_ulid(world: &World, entity: Entity, field: &str) -> Option<u128> {
    let instances = world
        .component_debug(TypeId::of::<ModelInstances>(), &entity)?
        .as_any()
        .downcast_ref::<ModelInstances>()?;
    instances
        .0
        .iter()
        .find(|(ulid, _)| model_instance_field_id(ulid, "position") == field)
        .map(|(ulid, _)| ulid.0)
}

/// Entities matching the current filter, in stable index order.
///
/// Index and generation alone identify a row; the label and component names
/// are only consulted for matching, and are recomputed on the next refresh.
fn matching_entities(world: &World, filter: &str) -> Vec<Entity> {
    let mut entities = world
        .entities()
        .take(MAX_SCANNED_ENTITIES)
        .collect::<Vec<_>>();
    entities.sort_by_key(|entity| entity.index);

    let needle = filter.trim().to_lowercase();
    if needle.is_empty() {
        return entities;
    }

    entities.retain(|entity| entity_matches(world, entity, &needle));
    entities
}

fn entity_matches(world: &World, entity: &Entity, needle: &str) -> bool {
    let index_needle = needle.trim_start_matches('#');
    if !index_needle.is_empty() && entity.index.to_string().contains(index_needle) {
        return true;
    }

    if crate::panels::entity_label(world, entity)
        .is_some_and(|label| label.to_lowercase().contains(needle))
    {
        return true;
    }

    world
        .entity_components(entity)
        .iter()
        .any(|(_, name)| name.to_lowercase().contains(needle))
}

/// Mirrors the state's filter into the text field unless the user is typing.
fn sync_filter(world: &mut World, filter: &str) {
    let Some(entity) = find(world, FILTER_ID) else {
        return;
    };
    if world
        .get_resource::<UiFocusState>()
        .is_some_and(|focus| focus.is_focused(entity))
    {
        return;
    }

    let current = world.get_component_store::<UiWidget>().and_then(|store| {
        store
            .get_component(entity.index)
            .and_then(|widget| match &widget.spec {
                UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
                _ => None,
            })
    });
    if current.as_deref() == Some(filter) {
        return;
    }

    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::TextBox { value, .. } = &mut widget.spec
    {
        *value = filter.to_string();
        let cursor = value.len();
        widget.cursor = cursor;
        widget.anchor = cursor;
        changed = true;
    }
    if changed {
        super::set_text(world, FILTER_ID, filter.to_string());
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

fn set_row_style(world: &mut World, entity: Entity, visible: bool, selected: bool) {
    set_style(world, entity, row_style(visible, selected));
}

fn set_visible_by_id(world: &mut World, id: &str, visible: bool) {
    if let Some(entity) = find(world, id) {
        super::set_visible(world, entity, visible);
    }
}

/// Switches a text box between free-form and numeric input.
fn set_text_box_numeric(world: &mut World, id: &str, numeric: bool) {
    let Some(entity) = find(world, id) else {
        return;
    };

    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::TextBox {
            numeric: current, ..
        } = &mut widget.spec
        && *current != numeric
    {
        *current = numeric;
        changed = true;
    }
    if changed {
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

/// Mirrors a field's buffered value into its text box unless the user is typing.
fn set_text_box_value(world: &mut World, id: &str, value: &str) {
    let Some(entity) = find(world, id) else {
        return;
    };
    if world
        .get_resource::<UiFocusState>()
        .is_some_and(|focus| focus.is_focused(entity))
    {
        return;
    }

    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::TextBox { value: current, .. } = &mut widget.spec
        && current != value
    {
        *current = value.to_string();
        let cursor = value.len();
        widget.cursor = cursor;
        widget.anchor = cursor;
        changed = true;
    }
    if changed {
        super::set_text(world, id, value.to_string());
        super::mark_dirty(world, entity, ignit_ui::UiDirty::PAINT);
    }
}

fn set_style(world: &mut World, entity: Entity, style: UiStyle) {
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned());
    if current.as_ref() == Some(&style) {
        return;
    }
    let _ = world.attach_component(&entity, style);
    super::mark_dirty(
        world,
        entity,
        ignit_ui::UiDirty::LAYOUT | ignit_ui::UiDirty::PAINT,
    );
}

fn set_despawn_visible(world: &mut World, visible: bool) {
    let Some(entity) = find(world, DESPAWN_ID) else {
        return;
    };
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .unwrap_or_default();
    if current.visible == Some(visible) {
        return;
    }
    let style = current.visible(visible);
    let _ = world.attach_component(&entity, style);
    super::mark_dirty(
        world,
        entity,
        ignit_ui::UiDirty::LAYOUT | ignit_ui::UiDirty::PAINT,
    );
}

fn find(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

#[cfg(test)]
mod tests {
    use ignit_ecs_bridge::CameraDescriptor;
    use ignit_ui::UiId;
    use winit::keyboard::KeyCode;

    use super::*;
    use crate::next::build_document;

    fn test_world() -> World {
        let mut world = World::new();
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        world
    }

    fn send(world: &mut World, event: UiEvent) {
        let mut events = world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .expect("ui events resource");
        events.send(event);
    }

    fn clear_events(world: &mut World) {
        let mut events = world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .expect("ui events resource");
        events.clear();
    }

    fn text_box_value(world: &World, entity: Entity) -> Option<String> {
        world.get_component_store::<UiWidget>().and_then(|store| {
            store
                .get_component(entity.index)
                .and_then(|widget| match &widget.spec {
                    UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
                    _ => None,
                })
        })
    }

    #[test]
    fn document_builds_with_the_ecs_window_and_fixed_rows() {
        let mut world = test_world();
        let (root, _) = build_document(&mut world).expect("document");

        let forest = world.get_resource::<ignit_ui::UiForest>().unwrap();
        assert!(forest.find(&WINDOW_ID.into()).is_some());
        assert!(forest.find(&FILTER_ID.into()).is_some());
        assert!(forest.find(&"debug_ecs_entity_0".into()).is_some());
        assert!(
            forest
                .find(&format!("debug_ecs_entity_{}", ENTITY_ROWS - 1).into())
                .is_some()
        );
        assert!(
            forest
                .find(&format!("debug_ecs_detail_{}", DETAIL_ROWS - 1).into())
                .is_some()
        );
        assert!(
            forest
                .find(&format!("debug_ecs_field_{}", DETAIL_ROWS - 1).into())
                .is_some()
        );
        assert!(
            forest
                .find(&format!("debug_ecs_option_{}", DETAIL_ROWS - 1).into())
                .is_some()
        );
        assert!(
            forest
                .find(&format!("debug_ecs_step_up_{}", DETAIL_ROWS - 1).into())
                .is_some()
        );
        assert!(
            forest
                .find(&format!("debug_ecs_apply_{}", DETAIL_ROWS - 1).into())
                .is_some()
        );
        assert!(forest.find(&ADD_INSTANCE_ID.into()).is_some());
        assert!(forest.find(&"debug_ecs_despawn".into()).is_some());
        assert!(forest.find(&crate::next::ROOT_ID.into()).is_some());
        assert_eq!(forest.find(&crate::next::ROOT_ID.into()), Some(root));
    }

    #[test]
    fn filter_event_updates_the_state() {
        let mut world = test_world();
        let (_, panel) = build_document(&mut world).expect("document");
        let filter = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&FILTER_ID.into())
            .expect("filter entity");

        send(
            &mut world,
            UiEvent::ValueChanged {
                entity: filter,
                id: UiId::from(FILTER_ID),
                value: "camera".into(),
            },
        );
        crate::next::handle_events(&mut world, panel);

        assert_eq!(
            world.get_resource::<DebugUiState>().unwrap().filter,
            "camera"
        );
    }

    #[test]
    fn row_action_selects_the_matching_entity() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");

        let (_, panel) = build_document(&mut world).expect("document");
        let row = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&"debug_ecs_entity_0".into())
            .expect("row entity");

        send(
            &mut world,
            UiEvent::Action {
                entity: row,
                id: UiId::from("debug_ecs_entity_0"),
                action: UiAction::new("debug_ecs_entity_0"),
            },
        );
        crate::next::handle_events(&mut world, panel);

        assert_eq!(
            world.get_resource::<DebugUiState>().unwrap().selected,
            Some(entity)
        );
    }

    #[test]
    fn set_without_typing_keeps_the_current_value() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let details = detail_fields(&world, &entity);
        let index = details
            .iter()
            .position(|detail| detail.key.as_ref().is_some_and(|key| key.field == "label"))
            .expect("label field");
        let apply = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{APPLY_PREFIX}{index}").into())
            .expect("apply button");
        send(
            &mut world,
            UiEvent::Action {
                entity: apply,
                id: UiId::from(format!("{APPLY_PREFIX}{index}")),
                action: UiAction::new(format!("{APPLY_PREFIX}{index}")),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let label = world
            .component_debug(TypeId::of::<CameraDescriptor>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<CameraDescriptor>()
                    .map(|camera| camera.label.clone())
            });
        assert_eq!(label.as_deref(), Some("Default"));
        assert!(
            world
                .get_resource::<DebugUiState>()
                .unwrap()
                .last_error
                .is_none()
        );
    }

    #[test]
    fn field_edit_event_applies_a_numeric_value() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let details = detail_fields(&world, &entity);
        let index = details
            .iter()
            .position(|detail| detail.key.as_ref().is_some_and(|key| key.field == "aspect"))
            .expect("aspect field");
        let key = details[index].key.clone().expect("field key");

        let input = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{FIELD_PREFIX}{index}").into())
            .expect("field input");
        send(
            &mut world,
            UiEvent::ValueChanged {
                entity: input,
                id: UiId::from(format!("{FIELD_PREFIX}{index}")),
                value: "1.5".into(),
            },
        );
        crate::next::handle_events(&mut world, panel);

        assert_eq!(
            world
                .get_resource::<DebugUiState>()
                .unwrap()
                .field_buffers
                .get(&key)
                .map(String::as_str),
            Some("1.5")
        );

        let apply = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{APPLY_PREFIX}{index}").into())
            .expect("apply button");
        send(
            &mut world,
            UiEvent::Action {
                entity: apply,
                id: UiId::from(format!("{APPLY_PREFIX}{index}")),
                action: UiAction::new(format!("{APPLY_PREFIX}{index}")),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let aspect = world
            .component_debug(TypeId::of::<CameraDescriptor>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<CameraDescriptor>()
                    .map(|camera| camera.aspect)
            });
        assert_eq!(aspect, Some(1.5));
        assert!(
            !world
                .get_resource::<DebugUiState>()
                .unwrap()
                .field_buffers
                .contains_key(&key),
            "a successful apply clears the field buffer"
        );
    }

    #[test]
    fn field_buffer_survives_refresh() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let details = detail_fields(&world, &entity);
        let index = details
            .iter()
            .position(|detail| detail.key.as_ref().is_some_and(|key| key.field == "aspect"))
            .expect("aspect field");

        let input = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{FIELD_PREFIX}{index}").into())
            .expect("field input");
        send(
            &mut world,
            UiEvent::ValueChanged {
                entity: input,
                id: UiId::from(format!("{FIELD_PREFIX}{index}")),
                value: "2.5".into(),
            },
        );
        crate::next::handle_events(&mut world, panel);
        refresh(&mut world);

        assert_eq!(text_box_value(&world, input).as_deref(), Some("2.5"));
    }

    #[test]
    fn model_instance_actions_add_and_remove_instances() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, ModelInstances::new())
            .expect("model instances attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let add = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&ADD_INSTANCE_ID.into())
            .expect("add button");
        send(
            &mut world,
            UiEvent::Action {
                entity: add,
                id: UiId::from(ADD_INSTANCE_ID),
                action: UiAction::new(ADD_INSTANCE_ID),
            },
        );
        crate::next::handle_events(&mut world, panel);
        clear_events(&mut world);

        let count = world
            .component_debug(TypeId::of::<ModelInstances>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<ModelInstances>()
                    .map(|instances| instances.0.len())
            });
        assert_eq!(count, Some(1));

        let remove_index = detail_fields(&world, &entity)
            .iter()
            .position(|detail| detail.remove_instance)
            .expect("a removable model instance row");
        let remove = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{REMOVE_PREFIX}{remove_index}").into())
            .expect("remove button");
        send(
            &mut world,
            UiEvent::Action {
                entity: remove,
                id: UiId::from(format!("{REMOVE_PREFIX}{remove_index}")),
                action: UiAction::new(format!("{REMOVE_PREFIX}{remove_index}")),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let count = world
            .component_debug(TypeId::of::<ModelInstances>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<ModelInstances>()
                    .map(|instances| instances.0.len())
            });
        assert_eq!(count, Some(0));
    }

    #[test]
    fn detail_rows_are_bounded_for_large_component_lists() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        let mut instances = ModelInstances::new();
        for _ in 0..DETAIL_ROWS {
            instances.add_identity_instance();
        }
        world
            .attach_component(&entity, instances)
            .expect("model instances attach");

        let rows = detail_fields(&world, &entity);
        assert_eq!(rows.len(), DETAIL_ROWS);
        assert!(rows.iter().all(|row| row.editable));
    }

    #[test]
    fn refresh_populates_the_rows_after_layout() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");

        let (root, _) = build_document(&mut world).expect("document");
        world
            .get_resource_mut::<DebugUiState>()
            .unwrap()
            .next_visible = true;
        world
            .get_resource_mut::<DebugUiState>()
            .unwrap()
            .next_panels[PanelId::Ecs.index()] = true;
        crate::next::set_visible(&mut world, root, true);
        refresh(&mut world);

        let mut measure = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut measure);

        let window = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&WINDOW_ID.into()))
            .expect("window");
        let computed = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| store.get_component(window.index).copied())
            .expect("window layout");
        assert!(computed.visible);
        assert_eq!((computed.rect.width, computed.rect.height), (720.0, 450.0));

        let row = world
            .get_resource::<ignit_ui::UiForest>()
            .and_then(|forest| forest.find(&"debug_ecs_entity_0".into()))
            .expect("row");
        let text = world
            .get_component_store::<ignit_ui::UiText>()
            .and_then(|store| store.get_component(row.index).cloned())
            .expect("row text");
        assert!(text.value.contains(&format!("#{}", entity.index)));
        assert!(text.value.contains("Camera"));
    }

    #[test]
    fn refresh_mirrors_the_filter_unless_the_field_is_focused() {
        let mut world = test_world();
        let _ = build_document(&mut world).expect("document");
        let filter = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&FILTER_ID.into())
            .expect("filter entity");

        world.get_resource_mut::<DebugUiState>().unwrap().filter = "camera".into();
        refresh(&mut world);
        assert_eq!(text_box_value(&world, filter).as_deref(), Some("camera"));

        ignit_ui::focus_entity(&mut world, filter);
        world.get_resource_mut::<DebugUiState>().unwrap().filter = "cam".into();
        refresh(&mut world);
        assert_eq!(
            text_box_value(&world, filter).as_deref(),
            Some("camera"),
            "typing must not be overwritten by the refresh"
        );
    }

    #[test]
    fn filter_matches_index_label_and_component_name() {
        let mut world = test_world();
        let camera = world.spawn_entity();
        world
            .attach_component(&camera, CameraDescriptor::default())
            .expect("camera attach");

        assert!(entity_matches(&world, &camera, &camera.index.to_string()));
        assert!(entity_matches(&world, &camera, "camera"));
        assert!(entity_matches(&world, &camera, "cameradescriptor"));
        assert!(!entity_matches(&world, &camera, "definitely-missing"));
    }

    #[test]
    fn projection_mode_is_a_dropdown_and_applies_the_selection() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        refresh(&mut world);

        let details = detail_fields(&world, &entity);
        let index = details
            .iter()
            .position(|detail| {
                detail
                    .key
                    .as_ref()
                    .is_some_and(|key| key.field == "projection_mode")
            })
            .expect("projection mode field");
        assert!(matches!(
            details[index].kind,
            EditableFieldKind::Options(["perspective", "orthographic"])
        ));

        let option = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{OPTION_PREFIX}{index}").into())
            .expect("option dropdown");
        let options = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(option.index).cloned())
            .and_then(|widget| match widget.spec {
                UiWidgetSpec::Dropdown { options, .. } => Some(options),
                _ => None,
            });
        assert_eq!(
            options,
            Some(vec!["perspective".to_string(), "orthographic".to_string()])
        );

        send(
            &mut world,
            UiEvent::ValueChanged {
                entity: option,
                id: UiId::from(format!("{OPTION_PREFIX}{index}")),
                value: "1".into(),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let mode = world
            .component_debug(TypeId::of::<CameraDescriptor>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<CameraDescriptor>()
                    .map(|camera| camera.projection_mode)
            });
        assert_eq!(mode, Some(ignit_camera::ProjectionMode::Orthographic));
    }

    #[test]
    fn step_buttons_adjust_numeric_fields() {
        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, CameraDescriptor::default())
            .expect("camera attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let details = detail_fields(&world, &entity);
        let index = details
            .iter()
            .position(|detail| detail.key.as_ref().is_some_and(|key| key.field == "aspect"))
            .expect("aspect field");

        let step_up = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{STEP_UP_PREFIX}{index}").into())
            .expect("step up button");
        send(
            &mut world,
            UiEvent::Action {
                entity: step_up,
                id: UiId::from(format!("{STEP_UP_PREFIX}{index}")),
                action: UiAction::new(format!("{STEP_UP_PREFIX}{index}")),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let aspect = world
            .component_debug(TypeId::of::<CameraDescriptor>(), &entity)
            .and_then(|handle| {
                handle
                    .as_any()
                    .downcast_ref::<CameraDescriptor>()
                    .map(|camera| camera.aspect)
            })
            .expect("camera aspect");
        assert!((aspect - (16.0 / 9.0 + 0.1)).abs() < 1e-3);
    }

    #[test]
    fn long_read_only_previews_can_be_expanded() {
        #[derive(Debug)]
        #[allow(dead_code)]
        struct LongPreview(String);

        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, LongPreview("value ".repeat(80)))
            .expect("long preview attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (_, panel) = build_document(&mut world).expect("document");
        let collapsed = detail_fields(&world, &entity);
        assert!(collapsed[0].label.contains("[+]"));
        assert!(collapsed[0].value.ends_with('…'));

        let label = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{DETAIL_LABEL_PREFIX}0").into())
            .expect("detail label");
        send(
            &mut world,
            UiEvent::Action {
                entity: label,
                id: UiId::from(format!("{EXPAND_PREFIX}0")),
                action: UiAction::new(format!("{EXPAND_PREFIX}0")),
            },
        );
        crate::next::handle_events(&mut world, panel);

        let expanded = detail_fields(&world, &entity);
        assert!(expanded[0].label.contains("[-]"));
        assert!(!expanded[0].value.ends_with('…'));
        assert!(expanded[0].value.len() > collapsed[0].value.len());
    }

    #[test]
    fn read_only_previews_wrap_inside_the_detail_list() {
        #[derive(Debug)]
        #[allow(dead_code)]
        struct LongPreview(String);

        let mut world = test_world();
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, LongPreview("value ".repeat(80)))
            .expect("long preview attach");
        world.get_resource_mut::<DebugUiState>().unwrap().selected = Some(entity);

        let (root, _) = build_document(&mut world).expect("document");
        world
            .get_resource_mut::<DebugUiState>()
            .unwrap()
            .next_visible = true;
        world
            .get_resource_mut::<DebugUiState>()
            .unwrap()
            .next_panels[PanelId::Ecs.index()] = true;
        crate::next::set_visible(&mut world, root, true);
        refresh(&mut world);

        let mut text = ignit_ui_text::TextEngine::new();
        ignit_ui::update(&mut world, &mut text);

        let label = world
            .get_resource::<ignit_ui::UiForest>()
            .unwrap()
            .find(&format!("{DETAIL_LABEL_PREFIX}0").into())
            .expect("detail label");
        let computed = world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| store.get_component(label.index).copied())
            .expect("label layout");
        assert!(
            computed.rect.height > 30.0,
            "a long preview should wrap onto several lines, height was {} (width {})",
            computed.rect.height,
            computed.rect.width
        );
        assert!(
            computed.rect.width < 450.0,
            "the detail column should stay inside the window, width was {}",
            computed.rect.width
        );
    }
}
