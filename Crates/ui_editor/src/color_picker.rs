//! Shared color-picker field, floating RGBA panel, and event helpers.
//!
//! The UI editor, standalone scene editor, and unified editor all edit
//! [`ignit_editor::PropertyKind::Color`] properties. They use the same
//! swatch-plus-hex field and floating panel built here so colors can be picked
//! with RGBA sliders or direct hex input without duplicating the widget code.

use ignit_ecs::World;
use ignit_editor::{EditorShell, PropertyValue};
use ignit_ui::{
    UiAlign, UiBorder, UiColor, UiDimension, UiDirty, UiDocumentNode, UiEdges, UiFocusState,
    UiHandle, UiId, UiJustify, UiLayout, UiStyle, UiText, UiTextStyle, UiWidget, UiWidgetSpec,
};

use crate::ui::{format_hex, parse_hex, text_field};

/// Width of the floating color-picker panel in logical pixels.
pub const PANEL_WIDTH: f32 = 272.0;
/// Height of the floating color-picker panel in logical pixels.
pub const PANEL_HEIGHT: f32 = 190.0;

const CHANNELS: [(&str, &str); 4] = [("red", "R"), ("green", "G"), ("blue", "B"), ("alpha", "A")];

/// Active color-picker popup state owned by an editor.
#[derive(Clone, Debug)]
pub struct ColorPickerState {
    /// Property ID currently being edited.
    pub property: String,
    /// Current linear RGBA color.
    pub color: [f32; 4],
    /// Swatch node ID used to anchor the popup.
    pub anchor: String,
}

/// Builds a swatch and hex text field for a color property.
///
/// The returned wrapper node uses `{input_id}_field`; the hex field keeps
/// `input_id` so normal property events continue to target the property, while
/// the clickable swatch is `{input_id}_swatch`.
///
/// # Examples
///
/// ```
/// use ignit_ui_editor::color_picker::field;
///
/// let input = field("inspector_input_style.background", [0.2, 0.4, 0.6, 1.0], 130.0);
/// assert_eq!(input.id.as_str(), "inspector_input_style.background_field");
/// assert!(input.children.iter().any(|child| child.id.as_str() == "inspector_input_style.background_swatch"));
/// ```
pub fn field(input_id: &str, color: [f32; 4], width: f32) -> UiDocumentNode {
    let swatch_id = swatch_id(input_id);
    let hex_width = (width - 28.0).max(64.0);
    UiDocumentNode::new(format!("{input_id}_field"))
        .layout(
            UiLayout::row()
                .height(28.0)
                .gap(4.0)
                .align_items(UiAlign::Center)
                .shrink(1.0),
        )
        .child(swatch(&swatch_id, color, 24.0, true))
        .child(text_field(input_id, format_hex(color), false, hex_width))
}

/// Builds the hidden floating panel used to edit one RGBA color.
///
/// Every node ID is prefixed with `prefix`, including the panel itself
/// (`{prefix}_panel`), the live preview (`{prefix}_preview`), the hex field
/// (`{prefix}_hex`), the close button (`{prefix}_close`), and the four channel
/// sliders (`{prefix}_red`, `{prefix}_green`, `{prefix}_blue`,
/// `{prefix}_alpha`).
pub fn panel(prefix: &str, color: [f32; 4]) -> UiDocumentNode {
    let mut panel = UiDocumentNode::new(panel_id(prefix))
        .layout(
            UiLayout::column()
                .absolute()
                .size(PANEL_WIDTH, PANEL_HEIGHT)
                .padding(10.0)
                .gap(5.0)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(
            UiDocumentNode::new(format!("{prefix}_header"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(24.0)
                        .gap(4.0)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new(format!("{prefix}_title"))
                        .text("Color")
                        .layout(UiLayout::default().grow().shrink(1.0))
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            weight: 600,
                            ..Default::default()
                        })),
                )
                .child(
                    UiDocumentNode::new(close_id(prefix))
                        .layout(
                            UiLayout::row()
                                .size(22.0, 22.0)
                                .justify(UiJustify::Center)
                                .align_items(UiAlign::Center)
                                .shrink(0.0),
                        )
                        .widget(UiWidgetSpec::Button {
                            label: "Close".to_string(),
                        })
                        .focusable()
                        .style(UiStyle::default().class("panel").radius(4.0))
                        .child(
                            UiDocumentNode::new(format!("{prefix}_close_label"))
                                .text("×")
                                .style(UiStyle::default().padding_text(UiTextStyle {
                                    size: 14.0,
                                    weight: 600,
                                    ..Default::default()
                                })),
                        ),
                ),
        )
        .child(
            UiDocumentNode::new(format!("{prefix}_preview_row"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(28.0)
                        .gap(6.0)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .child(swatch(&format!("{prefix}_preview"), color, 48.0, false))
                .child(text_field(
                    format!("{prefix}_hex"),
                    format_hex(color),
                    false,
                    150.0,
                )),
        );
    for (index, (key, label)) in CHANNELS.iter().enumerate() {
        let channel = color[index];
        panel = panel.child(
            UiDocumentNode::new(format!("{prefix}_{key}_row"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(22.0)
                        .gap(6.0)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new(format!("{prefix}_{key}_label"))
                        .text(*label)
                        .layout(UiLayout::default().width(14.0).shrink(0.0))
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 12.0,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        })),
                )
                .child(
                    UiDocumentNode::new(format!("{prefix}_{key}"))
                        .layout(UiLayout::default().grow().height(20.0).shrink(1.0))
                        .widget(UiWidgetSpec::Slider {
                            value: channel,
                            min: 0.0,
                            max: 1.0,
                        })
                        .focusable()
                        .style(UiStyle::default()),
                )
                .child(
                    UiDocumentNode::new(format!("{prefix}_{key}_value"))
                        .text(channel_label(channel))
                        .layout(
                            UiLayout::row()
                                .width(34.0)
                                .height(20.0)
                                .justify(UiJustify::End)
                                .align_items(UiAlign::Center)
                                .shrink(0.0),
                        )
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 11.0,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        })),
                ),
        );
    }
    panel
}

/// Returns the panel node ID for `prefix`.
pub fn panel_id(prefix: &str) -> String {
    format!("{prefix}_panel")
}

/// Returns the close-button node ID for `prefix`.
pub fn close_id(prefix: &str) -> String {
    format!("{prefix}_close")
}

/// Returns whether `id` is a color swatch click target.
pub fn is_swatch(id: &str) -> bool {
    id.ends_with("_swatch")
}

/// Returns whether `id` is the panel close button for `prefix`.
pub fn is_close(prefix: &str, id: &str) -> bool {
    id == close_id(prefix)
}

/// Opens the floating picker for the color property whose swatch was clicked.
///
/// `input_prefix` is the inspector input prefix for the owning editor, such as
/// `inspector_input_` or `editor_app_inspector_`. Returns `true` when the click
/// targeted a known color property and the panel was shown.
pub fn open_from_swatch(
    world: &mut World,
    picker: &mut Option<ColorPickerState>,
    prefix: &str,
    root_id: &str,
    input_prefix: &str,
    swatch_click: &str,
) -> bool {
    let Some(input_id) = swatch_click.strip_suffix("_swatch") else {
        return false;
    };
    let Some(property) = input_id.strip_prefix(input_prefix) else {
        return false;
    };
    let Some(color) = world.get_resource::<EditorShell>().and_then(|shell| {
        shell
            .properties()
            .into_iter()
            .find(|descriptor| descriptor.id == property)
            .and_then(|descriptor| descriptor.value.color())
    }) else {
        return false;
    };
    *picker = Some(ColorPickerState {
        property: property.to_string(),
        color,
        anchor: swatch_click.to_string(),
    });
    if let Some(handle) = UiHandle::find(world, &UiId::from(panel_id(prefix))) {
        handle.set_visible(world, true);
    }
    set_panel_color(world, prefix, color);
    position_panel(
        world,
        root_id,
        swatch_click,
        &panel_id(prefix),
        PANEL_WIDTH,
        PANEL_HEIGHT,
    );
    true
}

/// Closes the floating picker and clears the active state.
pub fn close(world: &mut World, picker: &mut Option<ColorPickerState>, prefix: &str) {
    *picker = None;
    if let Some(handle) = UiHandle::find(world, &UiId::from(panel_id(prefix))) {
        handle.set_visible(world, false);
    }
}

/// Applies a slider or hex-field event from the floating panel.
///
/// Returns `true` when the event belongs to the panel and was consumed. The
/// edited property is updated through `EditorShell::set_property_live` so
/// undo grouping behaves the same as direct inspector editing.
pub fn handle_event(
    world: &mut World,
    picker: &mut Option<ColorPickerState>,
    prefix: &str,
    input_prefix: &str,
    event_id: &str,
    raw: &str,
) -> bool {
    let panel_prefix = format!("{prefix}_");
    if !event_id.starts_with(&panel_prefix) {
        return false;
    }
    let Some(picker) = picker.as_mut() else {
        return false;
    };
    let mut color = picker.color;
    if event_id == format!("{prefix}_hex") {
        let Some(parsed) = parse_hex(raw) else {
            return true;
        };
        color = parsed;
    } else {
        let Some(channel) = event_id
            .strip_prefix(&panel_prefix)
            .and_then(|name| CHANNELS.iter().position(|(key, _)| *key == name))
        else {
            return false;
        };
        let Ok(value) = raw.trim().parse::<f32>() else {
            return true;
        };
        color[channel] = value.clamp(0.0, 1.0);
    }
    picker.color = color;
    let property = picker.property.clone();
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        let _ = shell.set_property_live(&property, PropertyValue::Color(color));
    }
    set_panel_color(world, prefix, color);
    set_input_color(world, &format!("{input_prefix}{property}"), color);
    true
}

/// Mirrors a property edit to its swatch and, when open, its floating picker.
///
/// The focused hex field is left untouched so typing is not interrupted; its
/// swatch still updates immediately.
pub fn sync(
    world: &mut World,
    picker: &mut Option<ColorPickerState>,
    prefix: &str,
    input_prefix: &str,
    property: &str,
    color: [f32; 4],
) {
    if let Some(picker) = picker.as_mut()
        && picker.property == property
    {
        picker.color = color;
        set_panel_color(world, prefix, color);
    }
    set_input_color(world, &format!("{input_prefix}{property}"), color);
}

fn swatch(id: &str, color: [f32; 4], width: f32, clickable: bool) -> UiDocumentNode {
    let style = UiStyle {
        background: Some(UiColor::Rgba(color)),
        border: Some(UiBorder {
            width: 1.0,
            color: UiColor::token("border"),
        }),
        ..UiStyle::default().class("panel").radius(4.0)
    };
    let mut node = UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .size(width, 24.0)
                .justify(UiJustify::Center)
                .align_items(UiAlign::Center)
                .shrink(0.0),
        )
        .style(style);
    if clickable {
        node = node
            .widget(UiWidgetSpec::Button {
                label: "Color".to_string(),
            })
            .focusable();
    }
    node
}

fn swatch_id(input_id: &str) -> String {
    format!("{input_id}_swatch")
}

fn channel_label(value: f32) -> String {
    format!("{:.0}", value.clamp(0.0, 1.0) * 255.0)
}

fn set_panel_color(world: &mut World, prefix: &str, color: [f32; 4]) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(format!("{prefix}_preview")))
        && let Some(mut style) = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(handle.entity.index).cloned())
    {
        style.background = Some(UiColor::Rgba(color));
        handle.set_style(world, style);
    }
    set_textbox(world, &format!("{prefix}_hex"), &format_hex(color));
    for (index, (key, _)) in CHANNELS.iter().enumerate() {
        let value = color[index].clamp(0.0, 1.0);
        if let Some(handle) = UiHandle::find(world, &UiId::from(format!("{prefix}_{key}"))) {
            if let Some(store) = world.get_component_store_mut::<UiWidget>()
                && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
                && let UiWidgetSpec::Slider { value: current, .. } = &mut widget.spec
            {
                *current = value;
            }
            mark_dirty(world, handle.entity, UiDirty::PAINT);
        }
        if let Some(handle) = UiHandle::find(world, &UiId::from(format!("{prefix}_{key}_value"))) {
            handle.set_text(world, channel_label(value));
        }
    }
}

fn set_input_color(world: &mut World, input_id: &str, color: [f32; 4]) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(swatch_id(input_id)))
        && let Some(mut style) = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(handle.entity.index).cloned())
    {
        style.background = Some(UiColor::Rgba(color));
        handle.set_style(world, style);
    }
    set_textbox(world, input_id, &format_hex(color));
}

fn set_textbox(world: &mut World, id: &str, value: &str) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id.to_string())) else {
        return;
    };
    let focused = world
        .get_resource::<UiFocusState>()
        .is_some_and(|focus| focus.is_focused(handle.entity));
    if focused {
        return;
    }
    let _ = world.attach_component(&handle.entity, UiText::new(value));
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::TextBox { value: current, .. } = &mut widget.spec
        && current != value
    {
        *current = value.to_string();
        widget.cursor = value.len();
        widget.anchor = value.len();
        widget.scroll_x = 0.0;
        changed = true;
    }
    if changed {
        mark_dirty(
            world,
            handle.entity,
            UiDirty::TEXT | UiDirty::LAYOUT | UiDirty::PAINT,
        );
    }
}

fn mark_dirty(world: &mut World, entity: ignit_ecs::Entity, bits: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(dirty) = store.get_mut_store().get_component_mut(entity.index)
    {
        *dirty |= bits;
    }
}

fn position_panel(
    world: &mut World,
    root_id: &str,
    anchor_id: &str,
    panel_id: &str,
    width: f32,
    height: f32,
) {
    let Some(root) = UiHandle::find(world, &UiId::from(root_id.to_string())) else {
        return;
    };
    let Some(anchor) = UiHandle::find(world, &UiId::from(anchor_id.to_string())) else {
        return;
    };
    let Some(panel) = UiHandle::find(world, &UiId::from(panel_id.to_string())) else {
        return;
    };
    let (Some(root_rect), Some(anchor_rect)) = ({
        let Some(computed) = world.get_component_store::<ignit_ui::UiComputed>() else {
            return;
        };
        (
            computed
                .get_component(root.entity.index)
                .map(|value| value.rect),
            computed
                .get_component(anchor.entity.index)
                .map(|value| value.rect),
        )
    }) else {
        return;
    };
    let margin = 8.0;
    let gap = 6.0;
    let min_x = root_rect.x + margin;
    let max_x = (root_rect.x + root_rect.width - width - margin).max(min_x);
    let x = (anchor_rect.x + anchor_rect.width + gap)
        .clamp(min_x, max_x)
        .max(min_x);
    let min_y = root_rect.y + margin;
    let max_y = (root_rect.y + root_rect.height - height - margin).max(min_y);
    let below = anchor_rect.y + anchor_rect.height + gap;
    let above = anchor_rect.y - height - gap;
    let y = if below <= max_y {
        below
    } else {
        above.clamp(min_y, max_y)
    };
    let current = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(panel.entity.index).cloned())
        .unwrap_or_else(UiLayout::column);
    let desired = current
        .clone()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(x),
            right: UiDimension::Auto,
            top: UiDimension::Length(y),
            bottom: UiDimension::Auto,
        })
        .size(width, height);
    if current != desired {
        panel.set_layout(world, desired);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ui::UiBuilder;

    fn find_id(node: &UiDocumentNode, id: &str) -> bool {
        node.id.as_str() == id || node.children.iter().any(|child| find_id(child, id))
    }

    #[test]
    fn field_contains_swatch_and_hex_input() {
        let input_id = "inspector_input_style.background";
        let node = field(input_id, [0.2, 0.4, 0.6, 1.0], 130.0);
        assert_eq!(node.id.as_str(), format!("{input_id}_field"));
        assert!(find_id(&node, &swatch_id(input_id)));
        assert!(find_id(&node, input_id));
        assert!(is_swatch(&swatch_id(input_id)));
    }

    #[test]
    fn panel_contains_preview_hex_and_rgba_sliders() {
        let prefix = "test_color_picker";
        let node = panel(prefix, [0.2, 0.4, 0.6, 1.0]);
        assert_eq!(node.id.as_str(), panel_id(prefix));
        for id in [
            format!("{prefix}_preview"),
            format!("{prefix}_hex"),
            close_id(prefix),
            format!("{prefix}_red"),
            format!("{prefix}_green"),
            format!("{prefix}_blue"),
            format!("{prefix}_alpha"),
        ] {
            assert!(find_id(&node, &id), "missing {id}");
        }
        assert!(is_close(prefix, &close_id(prefix)));
    }

    #[test]
    fn panel_color_updates_preview_hex_and_sliders() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let prefix = "test_color_picker";
        let root = panel(prefix, [0.0, 0.0, 0.0, 1.0]);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let color = [0.25, 0.5, 0.75, 1.0];
        set_panel_color(&mut world, prefix, color);

        let preview = UiHandle::find(&world, &UiId::from(format!("{prefix}_preview"))).unwrap();
        let background = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(preview.entity.index)
                .and_then(|style| style.background.clone())
        });
        assert_eq!(background, Some(UiColor::Rgba(color)));

        let hex = UiHandle::find(&world, &UiId::from(format!("{prefix}_hex"))).unwrap();
        let hex_value = world.get_component_store::<UiWidget>().and_then(|store| {
            store
                .get_component(hex.entity.index)
                .map(|widget| match &widget.spec {
                    UiWidgetSpec::TextBox { value, .. } => value.clone(),
                    _ => String::new(),
                })
        });
        assert_eq!(hex_value.as_deref(), Some(format_hex(color).as_str()));

        let red = UiHandle::find(&world, &UiId::from(format!("{prefix}_red"))).unwrap();
        let slider = world.get_component_store::<UiWidget>().and_then(|store| {
            store
                .get_component(red.entity.index)
                .map(|widget| match &widget.spec {
                    UiWidgetSpec::Slider { value, .. } => *value,
                    _ => -1.0,
                })
        });
        assert_eq!(slider, Some(0.25));
        let value = UiHandle::find(&world, &UiId::from(format!("{prefix}_red_value"))).unwrap();
        let label = world.get_component_store::<UiText>().and_then(|store| {
            store
                .get_component(value.entity.index)
                .map(|text| text.value.clone())
        });
        assert_eq!(label.as_deref(), Some("64"));
    }
}
