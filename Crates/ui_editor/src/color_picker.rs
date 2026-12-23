//! Shared color-picker field, floating HSV wheel panel, and event helpers.
//!
//! The UI editor, standalone scene editor, and unified editor all edit
//! [`ignit_editor::PropertyKind::Color`] properties. They use the same
//! swatch-plus-hex field and floating panel built here. The panel combines an
//! HSV color wheel, RGB/HSV/HSL mode tabs with sliders and numeric text boxes,
//! an alpha slider, and direct hex entry.

use std::collections::HashMap;

use ignit_ecs::World;
use ignit_editor::{EditorShell, PropertyValue};
use ignit_ui::{
    UiAlign, UiBorder, UiColor, UiComputed, UiDimension, UiDirty, UiDocumentNode, UiEdges,
    UiEmbeddedTexture, UiEmbeddedTextures, UiFocusState, UiHandle, UiId, UiImage, UiImageStyle,
    UiInputState, UiJustify, UiLayout, UiPaintOrder, UiStyle, UiText, UiTextStyle, UiWidget,
    UiWidgetSpec,
};

use crate::ui::{format_hex, parse_hex, text_field};

/// Width of the floating color-picker panel in logical pixels.
pub const PANEL_WIDTH: f32 = 336.0;
/// Height of the floating color-picker panel in logical pixels.
pub const PANEL_HEIGHT: f32 = 406.0;
/// Embedded-texture key used by the generated HSV color wheel image.
pub const WHEEL_TEXTURE_KEY: &str = "embed:ignit_color_picker_wheel";

const WHEEL_SIZE: f32 = 160.0;
const WHEEL_TEXTURE_SIZE: u32 = 160;
const INDICATOR_SIZE: f32 = 12.0;
const PANEL_PAINT_ORDER: i32 = 1_450_000_000;
const MODE_BUTTON_WIDTH: f32 = 52.0;
const MODE_BUTTON_HEIGHT: f32 = 22.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ColorMode {
    #[default]
    Rgb,
    Hsv,
    Hsl,
    Hex,
}

impl ColorMode {
    const ALL: [Self; 4] = [Self::Rgb, Self::Hsv, Self::Hsl, Self::Hex];

    fn key(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::Hsv => "hsv",
            Self::Hsl => "hsl",
            Self::Hex => "hex",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Hsv => "HSV",
            Self::Hsl => "HSL",
            Self::Hex => "HEX",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }
}

/// Active color-picker popup state owned by an editor.
#[derive(Clone, Debug)]
pub struct ColorPickerState {
    /// Property ID currently being edited.
    pub property: String,
    /// Current linear RGBA color.
    pub color: [f32; 4],
    /// Swatch node ID used to anchor the popup.
    pub anchor: String,
    mode: ColorMode,
    hsv: [f32; 3],
    hsl: [f32; 3],
    wheel_dragging: bool,
}

impl ColorPickerState {
    fn new(property: String, anchor: String, color: [f32; 4]) -> Self {
        let rgb = [color[0], color[1], color[2]];
        Self {
            property,
            color,
            anchor,
            mode: ColorMode::Rgb,
            hsv: rgb_to_hsv(rgb),
            hsl: rgb_to_hsl(rgb),
            wheel_dragging: false,
        }
    }

    fn set_rgba(&mut self, color: [f32; 4]) {
        self.color = color.map(|channel| channel.clamp(0.0, 1.0));
        let hsv = rgb_to_hsv([self.color[0], self.color[1], self.color[2]]);
        let hsl = rgb_to_hsl([self.color[0], self.color[1], self.color[2]]);
        self.hsv = [
            if hsv[1] <= 1.0e-4 {
                self.hsv[0]
            } else {
                hsv[0]
            },
            hsv[1],
            hsv[2],
        ];
        self.hsl = [
            if hsl[1] <= 1.0e-4 {
                self.hsl[0]
            } else {
                hsl[0]
            },
            hsl[1],
            hsl[2],
        ];
    }

    fn set_hsv(&mut self, hsv: [f32; 3]) {
        let hsv = [
            hsv[0].clamp(0.0, 360.0),
            hsv[1].clamp(0.0, 1.0),
            hsv[2].clamp(0.0, 1.0),
        ];
        let rgb = hsv_to_rgb(hsv);
        self.hsv = hsv;
        self.color[0] = rgb[0];
        self.color[1] = rgb[1];
        self.color[2] = rgb[2];
        let hsl = rgb_to_hsl(rgb);
        self.hsl = [
            if hsl[1] <= 1.0e-4 {
                self.hsl[0]
            } else {
                hsl[0]
            },
            hsl[1],
            hsl[2],
        ];
    }

    fn set_hsl(&mut self, hsl: [f32; 3]) {
        let hsl = [
            hsl[0].clamp(0.0, 360.0),
            hsl[1].clamp(0.0, 1.0),
            hsl[2].clamp(0.0, 1.0),
        ];
        let rgb = hsl_to_rgb(hsl);
        self.hsl = hsl;
        self.color[0] = rgb[0];
        self.color[1] = rgb[1];
        self.color[2] = rgb[2];
        let hsv = rgb_to_hsv(rgb);
        self.hsv = [
            if hsv[1] <= 1.0e-4 {
                self.hsv[0]
            } else {
                hsv[0]
            },
            hsv[1],
            hsv[2],
        ];
    }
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
/// (`{prefix}_panel`), the HSV wheel (`{prefix}_wheel`), mode buttons
/// (`{prefix}_mode_rgb`, `_mode_hsv`, `_mode_hsl`, `_mode_hex`), channel
/// sliders and text boxes, the hex field (`{prefix}_hex`), and the close button
/// (`{prefix}_close`).
pub fn panel(prefix: &str, color: [f32; 4]) -> UiDocumentNode {
    let state = ColorPickerState::new(String::new(), String::new(), color);
    UiDocumentNode::new(panel_id(prefix))
        .layout(
            UiLayout::column()
                .absolute()
                .size(PANEL_WIDTH, PANEL_HEIGHT)
                .padding(10.0)
                .gap(6.0)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(header_row(prefix))
        .child(
            UiDocumentNode::new(format!("{prefix}_wheel_row"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(WHEEL_SIZE)
                        .justify(UiJustify::Center)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .child(wheel_node(prefix)),
        )
        .child(preview_row(prefix, color))
        .child(mode_row(prefix))
        .child(channel_group(
            prefix,
            "rgb_rows",
            true,
            vec![
                channel_row(
                    prefix,
                    "red",
                    "R",
                    0.0,
                    1.0,
                    state.color[0],
                    &format!("{:.0}", state.color[0] * 255.0),
                ),
                channel_row(
                    prefix,
                    "green",
                    "G",
                    0.0,
                    1.0,
                    state.color[1],
                    &format!("{:.0}", state.color[1] * 255.0),
                ),
                channel_row(
                    prefix,
                    "blue",
                    "B",
                    0.0,
                    1.0,
                    state.color[2],
                    &format!("{:.0}", state.color[2] * 255.0),
                ),
            ],
        ))
        .child(channel_group(
            prefix,
            "hsv_rows",
            false,
            vec![
                channel_row(
                    prefix,
                    "hsv_h",
                    "H",
                    0.0,
                    360.0,
                    state.hsv[0],
                    &format!("{:.0}", state.hsv[0]),
                ),
                channel_row(
                    prefix,
                    "hsv_s",
                    "S",
                    0.0,
                    1.0,
                    state.hsv[1],
                    &format!("{:.0}", state.hsv[1] * 100.0),
                ),
                channel_row(
                    prefix,
                    "hsv_v",
                    "V",
                    0.0,
                    1.0,
                    state.hsv[2],
                    &format!("{:.0}", state.hsv[2] * 100.0),
                ),
            ],
        ))
        .child(channel_group(
            prefix,
            "hsl_rows",
            false,
            vec![
                channel_row(
                    prefix,
                    "hsl_h",
                    "H",
                    0.0,
                    360.0,
                    state.hsl[0],
                    &format!("{:.0}", state.hsl[0]),
                ),
                channel_row(
                    prefix,
                    "hsl_s",
                    "S",
                    0.0,
                    1.0,
                    state.hsl[1],
                    &format!("{:.0}", state.hsl[1] * 100.0),
                ),
                channel_row(
                    prefix,
                    "hsl_l",
                    "L",
                    0.0,
                    1.0,
                    state.hsl[2],
                    &format!("{:.0}", state.hsl[2] * 100.0),
                ),
            ],
        ))
        .child(channel_row(
            prefix,
            "alpha",
            "A",
            0.0,
            1.0,
            state.color[3],
            &format!("{:.0}", state.color[3] * 255.0),
        ))
        .child(
            UiDocumentNode::new(format!("{prefix}_hex_hint"))
                .text("Enter #RRGGBB or #RRGGBBAA above")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(24.0)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .style(UiStyle::default().visible(false).padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
}

fn header_row(prefix: &str) -> UiDocumentNode {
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
        )
}

fn wheel_node(prefix: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("{prefix}_wheel"))
        .layout(UiLayout::default().size(WHEEL_SIZE, WHEEL_SIZE).shrink(0.0))
        .style(
            UiStyle::default()
                .radius(WHEEL_SIZE * 0.5)
                .image(UiImageStyle::default()),
        )
        .image(UiImage::new(WHEEL_TEXTURE_KEY))
        .focusable()
        .child(
            UiDocumentNode::new(format!("{prefix}_wheel_indicator"))
                .layout(
                    UiLayout::default()
                        .absolute()
                        .size(INDICATOR_SIZE, INDICATOR_SIZE)
                        .inset(UiEdges {
                            left: UiDimension::Length(0.0),
                            right: UiDimension::Auto,
                            top: UiDimension::Length(0.0),
                            bottom: UiDimension::Auto,
                        }),
                )
                .style(UiStyle {
                    background: Some(UiColor::Rgba([0.0, 0.0, 0.0, 0.35])),
                    border: Some(UiBorder {
                        width: 2.0,
                        color: UiColor::Rgba([1.0, 1.0, 1.0, 1.0]),
                    }),
                    radius: ignit_ui::UiCorners::all(INDICATOR_SIZE * 0.5),
                    ..Default::default()
                }),
        )
}

fn preview_row(prefix: &str, color: [f32; 4]) -> UiDocumentNode {
    UiDocumentNode::new(format!("{prefix}_preview_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .gap(6.0)
                .align_items(UiAlign::Center)
                .shrink(0.0),
        )
        .child(swatch(&format!("{prefix}_preview"), color, 52.0, false))
        .child(
            UiDocumentNode::new(format!("{prefix}_hex_label"))
                .text("HEX")
                .layout(UiLayout::default().width(26.0).shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(text_field(
            format!("{prefix}_hex"),
            format_hex(color),
            false,
            150.0,
        ))
}

fn mode_row(prefix: &str) -> UiDocumentNode {
    let mut row = UiDocumentNode::new(format!("{prefix}_mode_row")).layout(
        UiLayout::row()
            .width_full()
            .height(MODE_BUTTON_HEIGHT + 2.0)
            .gap(4.0)
            .align_items(UiAlign::Center)
            .shrink(0.0),
    );
    for mode in ColorMode::ALL {
        let id = mode_id(prefix, mode);
        row = row.child(
            UiDocumentNode::new(id.clone())
                .layout(
                    UiLayout::row()
                        .size(MODE_BUTTON_WIDTH, MODE_BUTTON_HEIGHT)
                        .justify(UiJustify::Center)
                        .align_items(UiAlign::Center)
                        .shrink(0.0),
                )
                .widget(UiWidgetSpec::Button {
                    label: mode.label().to_string(),
                })
                .focusable()
                .style(UiStyle::default().class("panel").radius(4.0))
                .child(
                    UiDocumentNode::new(format!("{id}_label"))
                        .text(mode.label())
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 11.0,
                            weight: 600,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            ..Default::default()
                        })),
                ),
        );
    }
    row
}

fn channel_group(
    prefix: &str,
    group_key: &str,
    visible: bool,
    rows: Vec<UiDocumentNode>,
) -> UiDocumentNode {
    let mut group = UiDocumentNode::new(format!("{prefix}_{group_key}"))
        .layout(UiLayout::column().width_full().gap(3.0).shrink(0.0))
        .style(UiStyle {
            visible: Some(visible),
            ..Default::default()
        });
    for row in rows {
        group = group.child(row);
    }
    group
}

fn channel_row(
    prefix: &str,
    key: &str,
    label: &str,
    min: f32,
    max: f32,
    value: f32,
    text_value: &str,
) -> UiDocumentNode {
    UiDocumentNode::new(format!("{prefix}_{key}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(26.0)
                .gap(6.0)
                .align_items(UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{prefix}_{key}_label"))
                .text(label)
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
                .widget(UiWidgetSpec::Slider { value, min, max })
                .focusable()
                .style(UiStyle::default()),
        )
        .child(text_field(
            format!("{prefix}_{key}_value"),
            text_value,
            true,
            62.0,
        ))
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

/// Whether the open panel for `prefix` contains `point`.
pub fn contains_pointer(world: &World, prefix: &str, point: ignit_ui::UiPoint) -> bool {
    let Some(entity) = world
        .get_resource::<ignit_ui::UiForest>()
        .and_then(|forest| forest.find(&UiId::from(panel_id(prefix))))
    else {
        return false;
    };
    world
        .get_component_store::<UiComputed>()
        .and_then(|store| store.get_component(entity.index).copied())
        .is_some_and(|computed| computed.visible && computed.rect.contains(point))
}

/// Ensures the generated HSV wheel texture exists in [`UiEmbeddedTextures`].
pub fn ensure_wheel_texture(world: &mut World) {
    if let Some(mut textures) = world.get_resource_mut::<UiEmbeddedTextures>() {
        if !textures.0.contains_key(WHEEL_TEXTURE_KEY) {
            textures
                .0
                .insert(WHEEL_TEXTURE_KEY.to_string(), wheel_texture());
        }
        return;
    }
    let mut textures = HashMap::new();
    textures.insert(WHEEL_TEXTURE_KEY.to_string(), wheel_texture());
    world.insert_resource(UiEmbeddedTextures(textures));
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
    ensure_wheel_texture(world);
    *picker = Some(ColorPickerState::new(
        property.to_string(),
        swatch_click.to_string(),
        color,
    ));
    raise_panel(world, root_id, &panel_id(prefix));
    if let Some(handle) = UiHandle::find(world, &UiId::from(panel_id(prefix))) {
        handle.set_visible(world, true);
    }
    if let Some(state) = picker.as_ref() {
        refresh_panel(world, prefix, state);
    }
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
    if let Some(state) = picker.as_mut() {
        state.wheel_dragging = false;
    }
    *picker = None;
    if let Some(handle) = UiHandle::find(world, &UiId::from(panel_id(prefix))) {
        handle.set_visible(world, false);
    }
}

/// Handles a mode-tab click inside the floating panel.
///
/// Returns `true` when `event_id` was a picker mode button and was consumed.
pub fn handle_click(
    world: &mut World,
    picker: &mut Option<ColorPickerState>,
    prefix: &str,
    event_id: &str,
) -> bool {
    let panel_prefix = format!("{prefix}_");
    let Some(rest) = event_id.strip_prefix(&panel_prefix) else {
        return false;
    };
    let Some(mode) = rest.strip_prefix("mode_").and_then(ColorMode::from_key) else {
        return false;
    };
    let Some(state) = picker.as_mut() else {
        return false;
    };
    state.mode = mode;
    refresh_panel(world, prefix, state);
    true
}

/// Applies a slider or text-field event from the floating panel.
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
    let Some(rest) = event_id.strip_prefix(&panel_prefix) else {
        return false;
    };
    let Some(state) = picker.as_mut() else {
        return false;
    };
    let changed = match rest {
        "hex" => match parse_hex(raw) {
            Some(color) => {
                state.set_rgba(color);
                true
            }
            None => false,
        },
        "alpha" => parse_unit(raw).is_some_and(|value| {
            state.color[3] = value;
            true
        }),
        "alpha_value" => parse_byte(raw).is_some_and(|value| {
            state.color[3] = value;
            true
        }),
        "red" => parse_unit(raw).is_some_and(|value| {
            let mut color = state.color;
            color[0] = value;
            state.set_rgba(color);
            true
        }),
        "green" => parse_unit(raw).is_some_and(|value| {
            let mut color = state.color;
            color[1] = value;
            state.set_rgba(color);
            true
        }),
        "blue" => parse_unit(raw).is_some_and(|value| {
            let mut color = state.color;
            color[2] = value;
            state.set_rgba(color);
            true
        }),
        "red_value" => parse_byte(raw).is_some_and(|value| {
            let mut color = state.color;
            color[0] = value;
            state.set_rgba(color);
            true
        }),
        "green_value" => parse_byte(raw).is_some_and(|value| {
            let mut color = state.color;
            color[1] = value;
            state.set_rgba(color);
            true
        }),
        "blue_value" => parse_byte(raw).is_some_and(|value| {
            let mut color = state.color;
            color[2] = value;
            state.set_rgba(color);
            true
        }),
        "hsv_h" => parse_degrees(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[0] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsv_s" => parse_unit(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[1] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsv_v" => parse_unit(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[2] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsv_h_value" => parse_degrees(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[0] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsv_s_value" => parse_percent(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[1] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsv_v_value" => parse_percent(raw).is_some_and(|value| {
            let mut hsv = state.hsv;
            hsv[2] = value;
            state.set_hsv(hsv);
            true
        }),
        "hsl_h" => parse_degrees(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[0] = value;
            state.set_hsl(hsl);
            true
        }),
        "hsl_s" => parse_unit(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[1] = value;
            state.set_hsl(hsl);
            true
        }),
        "hsl_l" => parse_unit(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[2] = value;
            state.set_hsl(hsl);
            true
        }),
        "hsl_h_value" => parse_degrees(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[0] = value;
            state.set_hsl(hsl);
            true
        }),
        "hsl_s_value" => parse_percent(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[1] = value;
            state.set_hsl(hsl);
            true
        }),
        "hsl_l_value" => parse_percent(raw).is_some_and(|value| {
            let mut hsl = state.hsl;
            hsl[2] = value;
            state.set_hsl(hsl);
            true
        }),
        _ => return false,
    };
    if changed {
        commit_picker(world, state, prefix, input_prefix);
    }
    true
}

/// Updates the color wheel when the pointer presses or drags on it.
///
/// Call once per frame from the owning editor system after event handling.
pub fn update_pointer(
    world: &mut World,
    picker: &mut Option<ColorPickerState>,
    prefix: &str,
    input_prefix: &str,
    input: &UiInputState,
) {
    let Some(state) = picker.as_mut() else {
        return;
    };
    sync_wheel_indicator(world, prefix, state);
    let Some(wheel) = UiHandle::find(world, &UiId::from(format!("{prefix}_wheel"))) else {
        state.wheel_dragging = false;
        return;
    };
    let rect = world.get_component_store::<UiComputed>().and_then(|store| {
        store
            .get_component(wheel.entity.index)
            .map(|computed| computed.rect)
    });
    let Some(rect) = rect else {
        state.wheel_dragging = false;
        return;
    };
    if input.primary_pressed && rect.contains(input.pointer) {
        state.wheel_dragging = true;
    }
    if !state.wheel_dragging {
        return;
    }
    if input.primary_down || input.primary_released {
        let center_x = rect.x + rect.width * 0.5;
        let center_y = rect.y + rect.height * 0.5;
        let radius = (rect.width.min(rect.height) * 0.5).max(1.0);
        let dx = input.pointer.x - center_x;
        let dy = input.pointer.y - center_y;
        let saturation = ((dx * dx + dy * dy).sqrt() / radius).clamp(0.0, 1.0);
        let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
        if (state.hsv[0] - hue).abs() > 0.01 || (state.hsv[1] - saturation).abs() > 0.0001 {
            let mut hsv = state.hsv;
            hsv[0] = hue;
            hsv[1] = saturation;
            state.set_hsv(hsv);
            commit_picker(world, state, prefix, input_prefix);
            sync_wheel_indicator(world, prefix, state);
        }
    }
    if input.primary_released || !input.primary_down {
        state.wheel_dragging = false;
    }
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
        picker.set_rgba(color);
        refresh_panel(world, prefix, picker);
    }
    set_input_color(world, &format!("{input_prefix}{property}"), color);
}

fn commit_picker(world: &mut World, picker: &ColorPickerState, prefix: &str, input_prefix: &str) {
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        let _ = shell.set_property_live(&picker.property, PropertyValue::Color(picker.color));
    }
    refresh_panel(world, prefix, picker);
    set_input_color(
        world,
        &format!("{input_prefix}{}", picker.property),
        picker.color,
    );
}

fn refresh_panel(world: &mut World, prefix: &str, state: &ColorPickerState) {
    set_swatch_background(
        world,
        &format!("{prefix}_preview"),
        Some(UiColor::Rgba(state.color)),
    );
    set_textbox(world, &format!("{prefix}_hex"), &format_hex(state.color));
    set_slider(world, &format!("{prefix}_red"), state.color[0]);
    set_slider(world, &format!("{prefix}_green"), state.color[1]);
    set_slider(world, &format!("{prefix}_blue"), state.color[2]);
    set_textbox(
        world,
        &format!("{prefix}_red_value"),
        &format!("{:.0}", state.color[0] * 255.0),
    );
    set_textbox(
        world,
        &format!("{prefix}_green_value"),
        &format!("{:.0}", state.color[1] * 255.0),
    );
    set_textbox(
        world,
        &format!("{prefix}_blue_value"),
        &format!("{:.0}", state.color[2] * 255.0),
    );

    set_slider(world, &format!("{prefix}_hsv_h"), state.hsv[0]);
    set_slider(world, &format!("{prefix}_hsv_s"), state.hsv[1]);
    set_slider(world, &format!("{prefix}_hsv_v"), state.hsv[2]);
    set_textbox(
        world,
        &format!("{prefix}_hsv_h_value"),
        &format!("{:.0}", state.hsv[0]),
    );
    set_textbox(
        world,
        &format!("{prefix}_hsv_s_value"),
        &format!("{:.0}", state.hsv[1] * 100.0),
    );
    set_textbox(
        world,
        &format!("{prefix}_hsv_v_value"),
        &format!("{:.0}", state.hsv[2] * 100.0),
    );

    set_slider(world, &format!("{prefix}_hsl_h"), state.hsl[0]);
    set_slider(world, &format!("{prefix}_hsl_s"), state.hsl[1]);
    set_slider(world, &format!("{prefix}_hsl_l"), state.hsl[2]);
    set_textbox(
        world,
        &format!("{prefix}_hsl_h_value"),
        &format!("{:.0}", state.hsl[0]),
    );
    set_textbox(
        world,
        &format!("{prefix}_hsl_s_value"),
        &format!("{:.0}", state.hsl[1] * 100.0),
    );
    set_textbox(
        world,
        &format!("{prefix}_hsl_l_value"),
        &format!("{:.0}", state.hsl[2] * 100.0),
    );

    set_slider(world, &format!("{prefix}_alpha"), state.color[3]);
    set_textbox(
        world,
        &format!("{prefix}_alpha_value"),
        &format!("{:.0}", state.color[3] * 255.0),
    );

    set_node_visible(
        world,
        &format!("{prefix}_rgb_rows"),
        state.mode == ColorMode::Rgb,
    );
    set_node_visible(
        world,
        &format!("{prefix}_hsv_rows"),
        state.mode == ColorMode::Hsv,
    );
    set_node_visible(
        world,
        &format!("{prefix}_hsl_rows"),
        state.mode == ColorMode::Hsl,
    );
    set_node_visible(
        world,
        &format!("{prefix}_hex_hint"),
        state.mode == ColorMode::Hex,
    );

    for mode in ColorMode::ALL {
        if let Some(handle) = UiHandle::find(world, &UiId::from(mode_id(prefix, mode))) {
            let selected = mode == state.mode;
            handle.update_style(world, |style| {
                style.background = selected.then_some(UiColor::Rgba([0.26, 0.62, 0.92, 0.55]));
            });
        }
    }
    sync_wheel_indicator(world, prefix, state);
}

fn sync_wheel_indicator(world: &mut World, prefix: &str, state: &ColorPickerState) {
    let Some(indicator) = UiHandle::find(world, &UiId::from(format!("{prefix}_wheel_indicator")))
    else {
        return;
    };
    let Some(wheel) = UiHandle::find(world, &UiId::from(format!("{prefix}_wheel"))) else {
        indicator.set_visible(world, false);
        return;
    };
    let Some(rect) = ({
        world.get_component_store::<UiComputed>().and_then(|store| {
            store
                .get_component(wheel.entity.index)
                .map(|value| value.rect)
        })
    }) else {
        indicator.set_visible(world, false);
        return;
    };
    if rect.width <= 1.0 || rect.height <= 1.0 {
        indicator.set_visible(world, false);
        return;
    }
    let radius = (rect.width.min(rect.height) * 0.5 - 8.0).max(1.0);
    let angle = state.hsv[0].to_radians();
    let distance = state.hsv[1] * radius;
    let x = rect.width * 0.5 + angle.cos() * distance - INDICATOR_SIZE * 0.5;
    let y = rect.height * 0.5 + angle.sin() * distance - INDICATOR_SIZE * 0.5;
    let desired = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(x),
            right: UiDimension::Auto,
            top: UiDimension::Length(y),
            bottom: UiDimension::Auto,
        })
        .size(INDICATOR_SIZE, INDICATOR_SIZE);
    let current = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(indicator.entity.index).cloned());
    if current.as_ref() != Some(&desired) {
        indicator.set_layout(world, desired);
    }
    let visible = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(indicator.entity.index)
            .and_then(|style| style.visible)
    });
    if visible != Some(true) {
        indicator.set_visible(world, true);
    }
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

fn mode_id(prefix: &str, mode: ColorMode) -> String {
    format!("{prefix}_mode_{}", mode.key())
}

fn parse_unit(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .map(|value| value.clamp(0.0, 1.0))
}

fn parse_byte(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .map(|value| (value.clamp(0.0, 255.0) / 255.0).clamp(0.0, 1.0))
}

fn parse_percent(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .map(|value| (value.clamp(0.0, 100.0) / 100.0).clamp(0.0, 1.0))
}

fn parse_degrees(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .map(|value| value.clamp(0.0, 360.0))
}

fn set_swatch_background(world: &mut World, id: &str, background: Option<UiColor>) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(id.to_string()))
        && let Some(mut style) = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(handle.entity.index).cloned())
    {
        style.background = background;
        handle.set_style(world, style);
    }
}

fn set_slider(world: &mut World, id: &str, value: f32) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id.to_string())) else {
        return;
    };
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::Slider { value: current, .. } = &mut widget.spec
    {
        *current = value;
    }
    mark_dirty(world, handle.entity, UiDirty::PAINT);
}

fn set_node_visible(world: &mut World, id: &str, visible: bool) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id.to_string())) else {
        return;
    };
    let current = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(handle.entity.index)
            .and_then(|style| style.visible)
    });
    if current != Some(visible) {
        handle.set_visible(world, visible);
    }
}

fn set_input_color(world: &mut World, input_id: &str, color: [f32; 4]) {
    set_swatch_background(world, &swatch_id(input_id), Some(UiColor::Rgba(color)));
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

fn raise_panel(world: &mut World, root_id: &str, panel_id: &str) {
    let Some(panel) = UiHandle::find(world, &UiId::from(panel_id.to_string())) else {
        return;
    };
    if let Some(root) = UiHandle::find(world, &UiId::from(root_id.to_string())) {
        let parent = world
            .get_component_store::<ignit_ui::UiNode>()
            .and_then(|store| {
                store
                    .get_component(panel.entity.index)
                    .and_then(|node| node.parent)
            });
        if parent != Some(root.entity) {
            ignit_ui::reparent(world, &panel.id, &root.id);
        }
    }
    let _ = world.attach_component(&panel.entity, UiPaintOrder(PANEL_PAINT_ORDER));
    mark_dirty(world, panel.entity, UiDirty::LAYOUT | UiDirty::PAINT);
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

fn wheel_texture() -> UiEmbeddedTexture {
    let size = WHEEL_TEXTURE_SIZE;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    let inv = 2.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5) * inv - 1.0;
            let dy = (y as f32 + 0.5) * inv - 1.0;
            let radius = (dx * dx + dy * dy).sqrt();
            if radius >= 1.0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let saturation = radius.clamp(0.0, 1.0);
            let rgb = hsv_to_rgb([hue, saturation, 1.0]);
            let edge = ((1.0 - radius) * size as f32 * 0.5).clamp(0.0, 1.0);
            pixels.extend_from_slice(&[
                (rgb[0] * 255.0).round() as u8,
                (rgb[1] * 255.0).round() as u8,
                (rgb[2] * 255.0).round() as u8,
                (edge * 255.0).round() as u8,
            ]);
        }
    }
    UiEmbeddedTexture {
        width: size,
        height: size,
        pixels,
    }
}

fn rgb_to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= 1.0e-6 {
        0.0
    } else if (max - r).abs() <= 1.0e-6 {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() <= 1.0e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let saturation = if max <= 1.0e-6 { 0.0 } else { delta / max };
    [
        hue.rem_euclid(360.0),
        saturation.clamp(0.0, 1.0),
        max.clamp(0.0, 1.0),
    ]
}

fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        (r + m).clamp(0.0, 1.0),
        (g + m).clamp(0.0, 1.0),
        (b + m).clamp(0.0, 1.0),
    ]
}

fn rgb_to_hsl([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let lightness = (max + min) * 0.5;
    let hue = if delta <= 1.0e-6 {
        0.0
    } else if (max - r).abs() <= 1.0e-6 {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() <= 1.0e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let saturation = if delta <= 1.0e-6 {
        0.0
    } else {
        delta / (1.0 - (2.0 * lightness - 1.0).abs()).max(1.0e-6)
    };
    [
        hue.rem_euclid(360.0),
        saturation.clamp(0.0, 1.0),
        lightness.clamp(0.0, 1.0),
    ]
}

fn hsl_to_rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = l - c * 0.5;
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        (r + m).clamp(0.0, 1.0),
        (g + m).clamp(0.0, 1.0),
        (b + m).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ui::{UiBuilder, UiPoint};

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
    fn panel_contains_wheel_modes_hex_and_channel_inputs() {
        let prefix = "test_color_picker";
        let node = panel(prefix, [0.2, 0.4, 0.6, 1.0]);
        assert_eq!(node.id.as_str(), panel_id(prefix));
        for id in [
            format!("{prefix}_preview"),
            format!("{prefix}_hex"),
            close_id(prefix),
            format!("{prefix}_wheel"),
            format!("{prefix}_wheel_indicator"),
            format!("{prefix}_mode_rgb"),
            format!("{prefix}_mode_hsv"),
            format!("{prefix}_mode_hsl"),
            format!("{prefix}_mode_hex"),
            format!("{prefix}_red"),
            format!("{prefix}_red_value"),
            format!("{prefix}_hsv_h"),
            format!("{prefix}_hsv_h_value"),
            format!("{prefix}_hsl_l"),
            format!("{prefix}_hsl_l_value"),
            format!("{prefix}_alpha"),
            format!("{prefix}_alpha_value"),
            format!("{prefix}_rgb_rows"),
            format!("{prefix}_hsv_rows"),
            format!("{prefix}_hsl_rows"),
            format!("{prefix}_hex_hint"),
        ] {
            assert!(find_id(&node, &id), "missing {id}");
        }
        assert!(is_close(prefix, &close_id(prefix)));
    }

    #[test]
    fn hsv_and_hsl_round_trip_primary_colors() {
        for (hsv, rgb) in [
            ([0.0, 1.0, 1.0], [1.0, 0.0, 0.0]),
            ([120.0, 1.0, 1.0], [0.0, 1.0, 0.0]),
            ([240.0, 1.0, 1.0], [0.0, 0.0, 1.0]),
            ([60.0, 1.0, 1.0], [1.0, 1.0, 0.0]),
        ] {
            let converted = hsv_to_rgb(hsv);
            for channel in 0..3 {
                assert!((converted[channel] - rgb[channel]).abs() < 1.0e-4);
            }
            let back = rgb_to_hsv(rgb);
            for channel in 0..3 {
                assert!((back[channel] - hsv[channel]).abs() < 1.0e-3);
            }
        }
        let hsl = rgb_to_hsl([0.2, 0.4, 0.6]);
        let back = hsl_to_rgb(hsl);
        for (expected, actual) in [0.2, 0.4, 0.6].into_iter().zip(back) {
            assert!((expected - actual).abs() < 1.0e-4);
        }
    }

    #[test]
    fn panel_color_updates_wheel_sliders_and_text_boxes() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let prefix = "test_color_picker";
        let root = panel(prefix, [0.0, 0.0, 0.0, 1.0]);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        if let Some(handle) = UiHandle::find(&world, &UiId::from(panel_id(prefix))) {
            handle.set_visible(&mut world, true);
        }
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let mut state = ColorPickerState::new(String::new(), String::new(), [0.25, 0.5, 0.75, 1.0]);
        refresh_panel(&mut world, prefix, &state);
        ignit_ui::update(&mut world, &mut text);

        let preview = UiHandle::find(&world, &UiId::from(format!("{prefix}_preview"))).unwrap();
        let background = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(preview.entity.index)
                .and_then(|style| style.background.clone())
        });
        assert_eq!(background, Some(UiColor::Rgba(state.color)));

        let hex = UiHandle::find(&world, &UiId::from(format!("{prefix}_hex"))).unwrap();
        let hex_value = world.get_component_store::<UiWidget>().and_then(|store| {
            store
                .get_component(hex.entity.index)
                .map(|widget| match &widget.spec {
                    UiWidgetSpec::TextBox { value, .. } => value.clone(),
                    _ => String::new(),
                })
        });
        assert_eq!(hex_value.as_deref(), Some(format_hex(state.color).as_str()));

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
        let red_text = UiHandle::find(&world, &UiId::from(format!("{prefix}_red_value"))).unwrap();
        let text_value = world.get_component_store::<UiWidget>().and_then(|store| {
            store
                .get_component(red_text.entity.index)
                .map(|widget| match &widget.spec {
                    UiWidgetSpec::TextBox { value, .. } => value.clone(),
                    _ => String::new(),
                })
        });
        assert_eq!(text_value.as_deref(), Some("64"));

        let indicator =
            UiHandle::find(&world, &UiId::from(format!("{prefix}_wheel_indicator"))).unwrap();
        let visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(indicator.entity.index)
                .and_then(|style| style.visible)
        });
        assert_eq!(visible, Some(true));

        state.mode = ColorMode::Hsv;
        refresh_panel(&mut world, prefix, &state);
        let rgb_visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(
                    UiHandle::find(&world, &UiId::from(format!("{prefix}_rgb_rows")))
                        .unwrap()
                        .entity
                        .index,
                )
                .and_then(|style| style.visible)
        });
        let hsv_visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(
                    UiHandle::find(&world, &UiId::from(format!("{prefix}_hsv_rows")))
                        .unwrap()
                        .entity
                        .index,
                )
                .and_then(|style| style.visible)
        });
        assert_eq!(rgb_visible, Some(false));
        assert_eq!(hsv_visible, Some(true));
    }

    #[test]
    fn mode_clicks_manual_fields_and_wheel_drag_update_state() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let prefix = "test_color_picker";
        let root = panel(prefix, [0.2, 0.4, 0.6, 1.0]);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        if let Some(handle) = UiHandle::find(&world, &UiId::from(panel_id(prefix))) {
            handle.set_visible(&mut world, true);
        }
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let mut picker = Some(ColorPickerState::new(
            "test.property".into(),
            "test_swatch".into(),
            [0.2, 0.4, 0.6, 1.0],
        ));
        refresh_panel(&mut world, prefix, picker.as_ref().unwrap());

        assert!(handle_click(
            &mut world,
            &mut picker,
            prefix,
            &format!("{prefix}_mode_hsv"),
        ));
        assert_eq!(picker.as_ref().unwrap().mode, ColorMode::Hsv);
        assert!(handle_event(
            &mut world,
            &mut picker,
            prefix,
            "input_",
            &format!("{prefix}_hsv_h_value"),
            "120",
        ));
        assert!((picker.as_ref().unwrap().hsv[0] - 120.0).abs() < 1.0e-4);
        assert!(handle_event(
            &mut world,
            &mut picker,
            prefix,
            "input_",
            &format!("{prefix}_red_value"),
            "255",
        ));
        assert!((picker.as_ref().unwrap().color[0] - 1.0).abs() < 1.0e-4);
        assert!(handle_event(
            &mut world,
            &mut picker,
            prefix,
            "input_",
            &format!("{prefix}_hex"),
            "#336699FF",
        ));
        let color = picker.as_ref().unwrap().color;
        assert!((color[0] - 0.2).abs() < 0.01);
        assert!((color[1] - 0.4).abs() < 0.01);
        assert!((color[2] - 0.6).abs() < 0.01);
        assert!(handle_event(
            &mut world,
            &mut picker,
            prefix,
            "input_",
            &format!("{prefix}_hsv_v"),
            "1.0",
        ));

        ignit_ui::update(&mut world, &mut text);
        let wheel = UiHandle::find(&world, &UiId::from(format!("{prefix}_wheel"))).unwrap();
        let rect = world
            .get_component_store::<UiComputed>()
            .unwrap()
            .get_component(wheel.entity.index)
            .unwrap()
            .rect;
        let mut input = UiInputState::default();
        input.pointer = UiPoint::new(rect.x + rect.width - 4.0, rect.y + rect.height * 0.5);
        input.primary_pressed = true;
        input.primary_down = true;
        update_pointer(&mut world, &mut picker, prefix, "input_", &input);
        let state = picker.as_ref().unwrap();
        let color = state.color;
        assert!(
            color[0] > 0.95,
            "right edge of wheel should select red: color={color:?} hsv={:?} rect={rect:?} pointer=({}, {})",
            state.hsv,
            input.pointer.x,
            input.pointer.y,
        );
        assert!(color[1] < 0.15 && color[2] < 0.15);
    }

    #[test]
    fn panel_content_fits_inside_panel_height() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let prefix = "test_color_picker";
        let root = panel(prefix, [0.2, 0.4, 0.6, 1.0]);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        if let Some(handle) = UiHandle::find(&world, &UiId::from(panel_id(prefix))) {
            handle.set_visible(&mut world, true);
        }
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let computed = world.get_component_store::<UiComputed>().unwrap();
        let panel_rect = computed
            .get_component(
                UiHandle::find(&world, &UiId::from(panel_id(prefix)))
                    .unwrap()
                    .entity
                    .index,
            )
            .unwrap()
            .rect;
        let alpha_rect = computed
            .get_component(
                UiHandle::find(&world, &UiId::from(format!("{prefix}_alpha_row")))
                    .unwrap()
                    .entity
                    .index,
            )
            .unwrap()
            .rect;
        assert!(
            alpha_rect.y + alpha_rect.height <= panel_rect.y + panel_rect.height + 0.5,
            "alpha row must fit inside the color picker panel"
        );
    }

    #[test]
    fn wheel_texture_is_generated_and_registered() {
        let mut world = World::new();
        ensure_wheel_texture(&mut world);
        let texture = world
            .get_resource::<UiEmbeddedTextures>()
            .and_then(|textures| textures.0.get(WHEEL_TEXTURE_KEY).cloned())
            .expect("wheel texture");
        assert_eq!(texture.width, WHEEL_TEXTURE_SIZE);
        assert_eq!(texture.height, WHEEL_TEXTURE_SIZE);
        assert_eq!(
            texture.pixels.len(),
            (WHEEL_TEXTURE_SIZE * WHEEL_TEXTURE_SIZE * 4) as usize
        );
        let center =
            ((WHEEL_TEXTURE_SIZE / 2) * WHEEL_TEXTURE_SIZE + WHEEL_TEXTURE_SIZE / 2) as usize * 4;
        assert!(
            texture.pixels[center + 3] > 200,
            "center of wheel is opaque"
        );
        let corner = 3;
        assert_eq!(texture.pixels[corner], 0, "corner of wheel is transparent");
    }
}
