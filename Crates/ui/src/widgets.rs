//! v1 widget state machines and paint commands.
//!
//! Widgets are ordinary ECS nodes with a [`UiWidget`] component. Interaction
//! is driven by the shared [`UiInputState`] and [`UiEvent`] stream, so widgets
//! never store closures.

use std::collections::HashSet;

use ignit_ecs::{Entity, Events, World};
use serde::{Deserialize, Serialize};

use crate::clipboard::UiClipboardResource;
use crate::draw::{UiDrawCommand, UiDrawList};
use crate::events::UiEvent;
use crate::focus::{self, UiFocusState};
use crate::forest::UiForest;
use crate::geometry::{UiPoint, UiRect};
use crate::id::UiId;
use crate::input::UiInputState;
use crate::layout::{UiDimension, UiLayout, UiPosition};
use crate::layout_engine::UiTextMeasure;
use crate::node::{UiComputed, UiDirty, UiNode, UiScroll};
use crate::style::{
    UiColor, UiCursorIcon, UiResolvedStyle, UiResolvedTextStyle, UiStyle, UiText, UiTextStyle,
    UiTextWrap, UiThemes,
};

/// Smallest width a floating window may be resized to, in logical pixels.
pub const MIN_FLOATING_WINDOW_WIDTH: f32 = 240.0;
/// Smallest height a floating window may be resized to, in logical pixels.
pub const MIN_FLOATING_WINDOW_HEIGHT: f32 = 160.0;
/// Height of a floating window's title bar, in logical pixels.
pub const FLOATING_WINDOW_TITLE_HEIGHT: f32 = 32.0;

/// Thickness of the resize band along a floating window's edges, in logical
/// pixels.
const FLOATING_WINDOW_RESIZE_EDGE: f32 = 6.0;
/// Size of the square resize zone at each floating-window corner, in logical
/// pixels.
const FLOATING_WINDOW_RESIZE_CORNER: f32 = 14.0;
/// Horizontal pointer travel in logical pixels for one numeric drag step.
const NUMERIC_DRAG_PIXELS_PER_STEP: f32 = 24.0;

/// One edge or corner of a floating window that can be dragged to resize it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiResizeHandle {
    /// The left edge; dragging changes the left inset and the width.
    Left,
    /// The right edge.
    Right,
    /// The top edge; dragging changes the top inset and the height.
    Top,
    /// The bottom edge.
    Bottom,
    /// The top-left corner.
    TopLeft,
    /// The top-right corner.
    TopRight,
    /// The bottom-left corner.
    BottomLeft,
    /// The bottom-right corner.
    BottomRight,
}

impl UiResizeHandle {
    /// Cursor that indicates which way this handle resizes.
    pub fn cursor(self) -> UiCursorIcon {
        match self {
            Self::Left => UiCursorIcon::ResizeWest,
            Self::Right => UiCursorIcon::ResizeEast,
            Self::Top => UiCursorIcon::ResizeNorth,
            Self::Bottom => UiCursorIcon::ResizeSouth,
            Self::TopLeft | Self::BottomRight => UiCursorIcon::ResizeNwSe,
            Self::TopRight | Self::BottomLeft => UiCursorIcon::ResizeNeSw,
        }
    }

    fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    fn moves_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }

    fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }

    fn moves_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

/// How a [`UiWidgetSpec::Graph`] series is painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiGraphStyle {
    /// Packed bars with touching sample edges.
    #[default]
    Bars,
    /// A dense one-pixel line.
    Line,
    /// A translucent fill below a line.
    Area,
    /// Small points at each sample.
    Scatter,
}

/// One line of a multi-series [`UiWidgetSpec::Graph`].
///
/// Values are drawn oldest first. A series with a transparent colour falls
/// back to the widget's palette, indexed by its position.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiGraphSeries {
    /// Sample values drawn oldest first.
    pub values: Vec<f32>,
    #[serde(default)]
    /// Linear RGBA colour used when per-sample colours are absent.
    pub color: [f32; 4],
    /// Optional per-sample colours. Missing or transparent entries fall back
    /// to [`Self::color`].
    #[serde(default)]
    pub colors: Vec<[f32; 4]>,
    /// Optional per-series override of the graph's style.
    #[serde(default)]
    pub style: Option<UiGraphStyle>,
}

impl UiGraphSeries {
    /// A series drawn in `color`.
    pub fn new(values: Vec<f32>, color: [f32; 4]) -> Self {
        Self {
            values,
            color,
            colors: Vec::new(),
            style: None,
        }
    }

    /// A series with one colour per sample.
    pub fn with_colors(mut self, colors: Vec<[f32; 4]>) -> Self {
        self.colors = colors;
        self
    }

    /// Overrides the graph style for this series.
    pub fn with_style(mut self, style: UiGraphStyle) -> Self {
        self.style = Some(style);
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
/// Widget-specific state and configuration.
pub enum UiWidgetSpec {
    #[default]
    /// Plain node with no widget behavior.
    None,
    /// Clickable button showing a label and emitting an action.
    Button {
        /// Button label text.
        label: String,
    },
    /// On/off toggle switch.
    Toggle {
        /// Whether the toggle is on.
        on: bool,
    },
    /// Checkbox with a checked state.
    Checkbox {
        /// Whether the checkbox is checked.
        checked: bool,
    },
    /// Numeric slider.
    Slider {
        /// Current slider value.
        value: f32,
        /// Minimum slider value.
        min: f32,
        /// Maximum slider value.
        max: f32,
    },
    /// Single- or multi-line text input backed by the clipboard and edit state.
    TextBox {
        /// Current text value.
        value: String,
        /// Placeholder shown while the value is empty.
        placeholder: String,
        /// Whether the text box accepts multiple lines.
        multiline: bool,
        /// Rejects characters that cannot appear in a number.
        #[serde(default)]
        numeric: bool,
        /// Optional wheel/drag step; enables Blender-style numeric field drag
        /// and mouse-wheel stepping.
        #[serde(default)]
        drag_step: Option<f32>,
        /// Optional inclusive lower bound for wheel/drag changes.
        #[serde(default)]
        drag_min: Option<f32>,
        /// Optional inclusive upper bound for wheel/drag changes.
        #[serde(default)]
        drag_max: Option<f32>,
        /// Round wheel/drag changes to integer values.
        #[serde(default)]
        drag_integer: bool,
        /// Display-only field. Selection, caret navigation, and copy remain
        /// available while edits are ignored.
        #[serde(default)]
        read_only: bool,
    },
    /// Determinate progress bar.
    ProgressBar {
        /// Progress fraction in `0.0..=1.0`.
        value: f32,
    },
    /// Dropdown selector with an open/closed option list.
    Dropdown {
        /// Option labels.
        options: Vec<String>,
        /// Selected option index.
        selected: usize,
        /// Whether the option list is open.
        open: bool,
    },
    /// Selectable list box.
    ListBox {
        /// Row labels.
        items: Vec<String>,
        /// Selected row index.
        selected: usize,
    },
    /// Mutually exclusive radio button group.
    RadioGroup {
        /// Option labels.
        options: Vec<String>,
        /// Selected option index.
        selected: usize,
        /// Whether radio buttons are laid out horizontally.
        horizontal: bool,
    },
    /// Tab strip.
    Tabs {
        /// Tab labels.
        tabs: Vec<String>,
        /// Active tab index.
        active: usize,
        #[serde(default)]
        /// Optional content node IDs corresponding to each tab.
        contents: Vec<UiId>,
    },
    /// Expandable/collapsible section.
    Collapsible {
        /// Whether the section is open.
        open: bool,
        /// Optional content node ID to show when open.
        content: Option<UiId>,
    },
    /// Draggable floating window with a title bar and resize handles.
    ///
    /// The layout engine reserves the title-bar height above normal-flow
    /// content unless the window is in a docked tab group (`UiDockTabbed`),
    /// where the dock tab strip already owns that space.
    FloatingWindow {
        /// Window title.
        title: String,
        /// Whether the window is open.
        open: bool,
    },
    /// Single-series sparkline graph.
    Sparkline {
        /// Sample values.
        values: Vec<f32>,
        /// Maximum sample value for vertical scaling.
        max: f32,
    },
    /// Several overlaid series, drawn with the requested style.
    Graph {
        /// Overlaid graph series.
        series: Vec<UiGraphSeries>,
        /// Maximum sample value for vertical scaling.
        max: f32,
        #[serde(default)]
        /// Graph paint style.
        style: UiGraphStyle,
        /// Bottom-to-top Y axis labels, e.g. `["0 ms", "10 ms", "20 ms"]`.
        #[serde(default)]
        y_labels: Vec<String>,
        /// Left-to-right X axis labels, e.g. `["-10s", "-5s", "now"]`.
        #[serde(default)]
        x_labels: Vec<String>,
    },
    /// Stereo waveform peak envelope drawn around a center line.
    Waveform {
        /// Per-bucket minimum amplitudes, paired with `maximums`.
        minimums: Vec<f32>,
        /// Per-bucket maximum amplitudes, paired with `minimums`.
        maximums: Vec<f32>,
        /// Amplitude mapped to the half height; values outside clamp to the edge.
        range: f32,
    },
    /// Row-major heatmap, used for spectrograms and similar matrices.
    Heatmap {
        /// Number of columns.
        columns: usize,
        /// Number of rows.
        rows: usize,
        /// Normalized cell values in `0.0..=1.0`, row-major from the top.
        values: Vec<f32>,
    },
    /// Tooltip text popup.
    Tooltip {
        /// Tooltip message.
        text: String,
    },
    /// Generic popup container.
    Popup {
        /// Whether the popup is open.
        open: bool,
    },
    /// Menu popup container.
    Menu {
        /// Whether the menu is open.
        open: bool,
    },
    /// Modal overlay container.
    Modal {
        /// Whether the modal is open.
        open: bool,
    },
    /// Horizontal divider rule.
    Divider,
}

#[derive(Clone, Debug)]
/// Widget state machine component attached to a UI node.
pub struct UiWidget {
    /// Widget specification and current state.
    pub spec: UiWidgetSpec,
    /// Whether a pointer drag is in progress.
    pub dragging: bool,
    /// Pointer position where the drag started.
    pub drag_start: Option<(f32, f32)>,
    /// Base value captured when the drag started.
    pub drag_base: (f32, f32),
    /// Text cursor byte index.
    pub cursor: usize,
    /// Text selection anchor byte index.
    pub anchor: usize,
    /// Horizontal text scroll offset.
    pub scroll_x: f32,
    /// Vertical text scroll offset.
    pub scroll_y: f32,
    /// Column target while moving between visual lines.
    pub goal_x: Option<f32>,
    /// Option row currently under the pointer.
    pub hovered_option: Option<usize>,
    /// Whether a text selection drag is in progress.
    pub text_drag: bool,
    /// Whether a numeric field drag has passed its click threshold.
    pub numeric_drag_moved: bool,
    /// Whether a floating-window resize drag is in progress.
    pub resizing: bool,
    /// Edge or corner currently being dragged, when [`Self::resizing`].
    pub resize_handle: Option<UiResizeHandle>,
    /// Pointer position where the resize started.
    pub resize_start: Option<(f32, f32)>,
    /// Window size captured when the resize started.
    pub resize_base: (f32, f32),
    /// Window inset captured when the resize started.
    pub resize_origin: (f32, f32),
    /// Monotonic raise offset for floating-window stacking.
    pub raise: i32,
    /// First visible option in an open dropdown.
    pub dropdown_scroll: usize,
    /// Header height captured when a dropdown opens.
    pub dropdown_header: f32,
    /// Whether an open dropdown list is drawn above its header.
    pub dropdown_up: bool,
    /// Number of option rows that fit in the available space.
    pub dropdown_visible: usize,
}

/// Allocates stable raise offsets so a clicked floating window stays above
/// windows raised earlier.
#[derive(Clone, Copy, Debug, Default)]
pub struct UiWindowOrder {
    /// Next raise offset to allocate for floating windows.
    pub next: i32,
}

impl UiWidget {
    /// Creates widget state for `spec` with cursor at the end of text.
    pub fn new(spec: UiWidgetSpec) -> Self {
        let cursor = match &spec {
            UiWidgetSpec::TextBox { value, .. } => value.len(),
            _ => 0,
        };
        Self {
            spec,
            dragging: false,
            drag_start: None,
            drag_base: (0.0, 0.0),
            cursor,
            anchor: cursor,
            scroll_x: 0.0,
            scroll_y: 0.0,
            goal_x: None,
            hovered_option: None,
            text_drag: false,
            numeric_drag_moved: false,
            resizing: false,
            resize_handle: None,
            resize_start: None,
            resize_base: (0.0, 0.0),
            resize_origin: (0.0, 0.0),
            raise: 0,
            dropdown_scroll: 0,
            dropdown_header: 0.0,
            dropdown_up: false,
            dropdown_visible: 0,
        }
    }
}

fn format_numeric_text(value: f32) -> String {
    if (value - value.round()).abs() < 1.0e-4 {
        format!("{value:.0}")
    } else {
        let formatted = format!("{value:.3}");
        formatted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Runs widget state changes. Call after hit testing/focus and before the draw
/// list is built.
pub fn update_widgets(world: &mut World, input: &UiInputState, measure: &mut dyn UiTextMeasure) {
    let events: Vec<UiEvent> = world
        .get_resource::<Events<UiEvent>>()
        .map(|events| events.read().cloned().collect())
        .unwrap_or_default();
    let clicks: HashSet<UiId> = events
        .iter()
        .filter_map(|event| match event {
            UiEvent::Click { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let focused = world
        .get_resource::<UiFocusState>()
        .and_then(|state| state.focused);

    let entities: Vec<Entity> = world.entities().collect();
    let pointer_target = crate::input::hit_test(world, input.pointer).map(|hit| hit.entity);
    let top_floating = top_floating_at(world, input.pointer);
    let mut changes: Vec<(Entity, UiWidget, Option<UiEvent>)> = Vec::new();
    let mut text_changes: Vec<(Entity, String)> = Vec::new();

    for entity in entities {
        let Some(mut widget) = world
            .get_component_store::<UiWidget>()
            .and_then(|store| store.get_component(entity.index).cloned())
        else {
            continue;
        };
        let Some(rect) = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(entity.index).copied())
        else {
            continue;
        };
        let dropdown_extras = world
            .get_component_store::<UiDropdownExtras>()
            .and_then(|store| store.get_component(entity.index).cloned());
        let id = world
            .get_component_store::<crate::node::UiNode>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|node| node.id.clone())
            })
            .unwrap_or_default();

        let mut spec = widget.spec.clone();
        let mut event = None;
        match &mut spec {
            UiWidgetSpec::Toggle { on } if clicks.contains(&id) => {
                *on = !*on;
                event = Some(UiEvent::ValueChanged {
                    entity,
                    id: id.clone(),
                    value: on.to_string(),
                });
            }
            UiWidgetSpec::Checkbox { checked } if clicks.contains(&id) => {
                *checked = !*checked;
                event = Some(UiEvent::ValueChanged {
                    entity,
                    id: id.clone(),
                    value: checked.to_string(),
                });
            }
            UiWidgetSpec::Slider { value, min, max } => {
                if input.primary_pressed && pointer_target == Some(entity) {
                    widget.dragging = true;
                }
                if widget.dragging && input.primary_down && rect.rect.width > 0.0 {
                    let t = ((input.pointer.x - rect.rect.x) / rect.rect.width).clamp(0.0, 1.0);
                    *value = *min + t * (*max - *min);
                    event = Some(UiEvent::ValueChanged {
                        entity,
                        id: id.clone(),
                        value: format!("{value:.3}"),
                    });
                }
                if input.primary_released {
                    widget.dragging = false;
                }
            }
            UiWidgetSpec::TextBox {
                value,
                numeric: true,
                drag_step: Some(step),
                drag_min,
                drag_max,
                drag_integer,
                read_only: false,
                ..
            } if ((input.primary_pressed || input.wheel != UiPoint::ZERO)
                && pointer_target == Some(entity))
                || widget.dragging =>
            {
                let step = (*step).abs().max(1.0e-6);
                let clamp = |value: f32| {
                    let mut value = value;
                    if let Some(minimum) = *drag_min {
                        value = value.max(minimum);
                    }
                    if let Some(maximum) = *drag_max {
                        value = value.min(maximum);
                    }
                    value
                };
                let mut changed_value: Option<String> = None;
                if input.wheel != UiPoint::ZERO
                    && !widget.dragging
                    && let Ok(current) = value.trim().parse::<f32>()
                {
                    let direction = if input.wheel.y > 0.0 { -1.0 } else { 1.0 };
                    let multiplier = if input.modifiers.shift { 4.0 } else { 1.0 };
                    let next = if *drag_integer {
                        clamp((current + direction * step * multiplier).round())
                    } else {
                        clamp(current + direction * step * 0.25 * multiplier)
                    };
                    let formatted = format_numeric_text(next);
                    if formatted != *value {
                        *value = formatted.clone();
                        changed_value = Some(formatted);
                    }
                }
                if input.primary_pressed && pointer_target == Some(entity) {
                    let current = value.trim().parse::<f32>().unwrap_or(0.0);
                    widget.dragging = true;
                    widget.drag_start = Some((input.pointer.x, input.pointer.y));
                    widget.drag_base = (current, 0.0);
                    widget.numeric_drag_moved = false;
                    widget.text_drag = false;
                }
                if widget.dragging
                    && (input.primary_down || input.primary_released)
                    && let Some((start_x, _)) = widget.drag_start
                {
                    let dx = input.pointer.x - start_x;
                    if dx.abs() > 3.0 {
                        widget.numeric_drag_moved = true;
                    }
                    if widget.numeric_drag_moved {
                        let multiplier = if input.modifiers.shift { 4.0 } else { 1.0 };
                        let delta = dx / NUMERIC_DRAG_PIXELS_PER_STEP * step * multiplier;
                        let next = if *drag_integer {
                            clamp((widget.drag_base.0 + delta).round())
                        } else {
                            clamp(widget.drag_base.0 + delta)
                        };
                        let formatted = format_numeric_text(next);
                        if formatted != *value {
                            *value = formatted.clone();
                            changed_value = Some(formatted);
                        }
                    }
                }
                if input.primary_released && widget.dragging {
                    widget.dragging = false;
                    widget.drag_start = None;
                    widget.numeric_drag_moved = false;
                }
                if let Some(formatted) = changed_value {
                    text_changes.push((entity, formatted.clone()));
                    event = Some(UiEvent::ValueChanged {
                        entity,
                        id: id.clone(),
                        value: formatted,
                    });
                }
            }
            UiWidgetSpec::TextBox {
                value,
                multiline,
                numeric,
                read_only,
                ..
            } if focused == Some(entity) => {
                let mut edited = value.clone();
                let mut cursor = widget.cursor.min(edited.len());
                let mut anchor = widget.anchor.min(edited.len());
                let mut changed = false;
                let edit_style = edit_text_style(world, entity);
                let content_width = rect.content.width.max(1.0);
                let content_height = rect.content.height.max(1.0);
                let text_width = measure.measure(&edited, &edit_style, None).width;
                let text_height = measure
                    .measure(&edited, &edit_style, Some(content_width))
                    .height;
                let max_scroll_x = if !*multiline || edit_style.wrap == UiTextWrap::NoWrap {
                    (text_width - content_width).max(0.0)
                } else {
                    0.0
                };
                let max_scroll_y = (text_height - content_height).max(0.0);

                if widget.text_drag && input.primary_down {
                    let over_right = input.pointer.x - (rect.content.x + content_width);
                    let over_left = input.pointer.x - rect.content.x;
                    if over_right > 0.0 {
                        widget.scroll_x += (over_right * 0.25).max(1.0);
                    } else if over_left < 0.0 {
                        widget.scroll_x += (over_left * 0.25).min(-1.0);
                    }
                    let over_bottom = input.pointer.y - (rect.content.y + content_height);
                    let over_top = input.pointer.y - rect.content.y;
                    if over_bottom > 0.0 {
                        widget.scroll_y += (over_bottom * 0.25).max(1.0);
                    } else if over_top < 0.0 {
                        widget.scroll_y += (over_top * 0.25).min(-1.0);
                    }
                    widget.scroll_x = widget.scroll_x.clamp(0.0, max_scroll_x);
                    widget.scroll_y = widget.scroll_y.clamp(0.0, max_scroll_y);
                }

                let pointer_x = input.pointer.x - rect.content.x + widget.scroll_x;
                let pointer_y = input.pointer.y - rect.content.y + widget.scroll_y;
                if input.primary_pressed && pointer_target == Some(entity) {
                    let next = measure.cursor_index(
                        &edited,
                        &edit_style,
                        content_width,
                        pointer_x,
                        pointer_y,
                    );
                    cursor = next;
                    if !input.modifiers.shift {
                        anchor = next;
                    }
                    widget.text_drag = true;
                    widget.goal_x = None;
                } else if widget.text_drag && input.primary_down {
                    cursor = measure.cursor_index(
                        &edited,
                        &edit_style,
                        content_width,
                        pointer_x,
                        pointer_y,
                    );
                }
                if input.primary_released {
                    widget.text_drag = false;
                }

                for key in &input.keys_pressed {
                    match key {
                        crate::input::UiKey::Character(character)
                            if !*read_only
                                && !input.modifiers.ctrl
                                && !input.modifiers.super_key =>
                        {
                            delete_selection(&mut edited, &mut cursor, &mut anchor);
                            edited.insert(cursor, *character);
                            cursor += character.len_utf8();
                            anchor = cursor;
                            changed = true;
                        }
                        crate::input::UiKey::Space
                            if !*read_only
                                && !input.modifiers.ctrl
                                && !input.modifiers.super_key =>
                        {
                            delete_selection(&mut edited, &mut cursor, &mut anchor);
                            edited.insert(cursor, ' ');
                            cursor += 1;
                            anchor = cursor;
                            changed = true;
                        }
                        crate::input::UiKey::Backspace if !*read_only => {
                            if selection_range(cursor, anchor).is_some() {
                                delete_selection(&mut edited, &mut cursor, &mut anchor);
                            } else if cursor > 0 {
                                let previous = prev_boundary(&edited, cursor);
                                edited.replace_range(previous..cursor, "");
                                cursor = previous;
                                anchor = cursor;
                            }
                            changed = true;
                        }
                        crate::input::UiKey::Delete if !*read_only => {
                            if selection_range(cursor, anchor).is_some() {
                                delete_selection(&mut edited, &mut cursor, &mut anchor);
                            } else if cursor < edited.len() {
                                let next = next_boundary(&edited, cursor);
                                edited.replace_range(cursor..next, "");
                            }
                            changed = true;
                        }
                        crate::input::UiKey::Enter if *multiline && !*read_only => {
                            delete_selection(&mut edited, &mut cursor, &mut anchor);
                            edited.insert(cursor, '\n');
                            cursor += 1;
                            anchor = cursor;
                            changed = true;
                        }
                        crate::input::UiKey::ArrowLeft
                            if input.modifiers.ctrl || input.modifiers.super_key =>
                        {
                            cursor = prev_word_boundary(&edited, cursor);
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::ArrowRight
                            if input.modifiers.ctrl || input.modifiers.super_key =>
                        {
                            cursor = next_word_boundary(&edited, cursor);
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::ArrowLeft => {
                            cursor = prev_boundary(&edited, cursor);
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::ArrowRight => {
                            cursor = next_boundary(&edited, cursor);
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::ArrowUp => {
                            let goal = widget.goal_x.unwrap_or_else(|| {
                                measure
                                    .cursor_rect(&edited, &edit_style, content_width, cursor)
                                    .map_or(0.0, |rect| rect[0])
                            });
                            cursor = measure.vertical_cursor(
                                &edited,
                                &edit_style,
                                content_width,
                                cursor,
                                true,
                                goal,
                            );
                            widget.goal_x = Some(goal);
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::ArrowDown => {
                            let goal = widget.goal_x.unwrap_or_else(|| {
                                measure
                                    .cursor_rect(&edited, &edit_style, content_width, cursor)
                                    .map_or(0.0, |rect| rect[0])
                            });
                            cursor = measure.vertical_cursor(
                                &edited,
                                &edit_style,
                                content_width,
                                cursor,
                                false,
                                goal,
                            );
                            widget.goal_x = Some(goal);
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::Home => {
                            let (start, _) =
                                measure.line_bounds(&edited, &edit_style, content_width, cursor);
                            cursor = start;
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::End => {
                            let (_, end) =
                                measure.line_bounds(&edited, &edit_style, content_width, cursor);
                            cursor = end;
                            widget.goal_x = None;
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::PageUp => {
                            let goal = widget.goal_x.unwrap_or_else(|| {
                                measure
                                    .cursor_rect(&edited, &edit_style, content_width, cursor)
                                    .map_or(0.0, |rect| rect[0])
                            });
                            let line_height = edit_style
                                .line_height
                                .unwrap_or(edit_style.size * 1.25)
                                .max(1.0);
                            let page = (content_height / line_height).floor().max(1.0) as usize;
                            for _ in 0..page {
                                cursor = measure.vertical_cursor(
                                    &edited,
                                    &edit_style,
                                    content_width,
                                    cursor,
                                    true,
                                    goal,
                                );
                            }
                            widget.goal_x = Some(goal);
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::PageDown => {
                            let goal = widget.goal_x.unwrap_or_else(|| {
                                measure
                                    .cursor_rect(&edited, &edit_style, content_width, cursor)
                                    .map_or(0.0, |rect| rect[0])
                            });
                            let line_height = edit_style
                                .line_height
                                .unwrap_or(edit_style.size * 1.25)
                                .max(1.0);
                            let page = (content_height / line_height).floor().max(1.0) as usize;
                            for _ in 0..page {
                                cursor = measure.vertical_cursor(
                                    &edited,
                                    &edit_style,
                                    content_width,
                                    cursor,
                                    false,
                                    goal,
                                );
                            }
                            widget.goal_x = Some(goal);
                            if !input.modifiers.shift {
                                anchor = cursor;
                            }
                        }
                        crate::input::UiKey::Character(character)
                            if (input.modifiers.ctrl || input.modifiers.super_key)
                                && character.eq_ignore_ascii_case(&'a') =>
                        {
                            anchor = 0;
                            cursor = edited.len();
                            widget.goal_x = None;
                        }
                        crate::input::UiKey::Character(character)
                            if (input.modifiers.ctrl || input.modifiers.super_key)
                                && character.eq_ignore_ascii_case(&'c') =>
                        {
                            if let Some((start, end)) = selection_range(cursor, anchor)
                                && let Some(clipboard) = world.get_resource::<UiClipboardResource>()
                            {
                                clipboard.set_text(edited[start..end].to_string());
                            }
                        }
                        crate::input::UiKey::Character(character)
                            if (input.modifiers.ctrl || input.modifiers.super_key)
                                && character.eq_ignore_ascii_case(&'x') =>
                        {
                            if let Some((start, end)) = selection_range(cursor, anchor) {
                                if let Some(clipboard) = world.get_resource::<UiClipboardResource>()
                                {
                                    clipboard.set_text(edited[start..end].to_string());
                                }
                                if !*read_only {
                                    delete_selection(&mut edited, &mut cursor, &mut anchor);
                                    changed = true;
                                }
                            }
                        }
                        crate::input::UiKey::Character(character)
                            if (input.modifiers.ctrl || input.modifiers.super_key)
                                && character.eq_ignore_ascii_case(&'v')
                                && !*read_only =>
                        {
                            let pasted = world
                                .get_resource::<UiClipboardResource>()
                                .and_then(|clipboard| clipboard.get_text());
                            if let Some(mut pasted) = pasted {
                                if !*multiline {
                                    pasted = pasted.replace(['\n', '\r'], " ");
                                }
                                delete_selection(&mut edited, &mut cursor, &mut anchor);
                                edited.insert_str(cursor, &pasted);
                                cursor += pasted.len();
                                anchor = cursor;
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                }
                if !*read_only
                    && !input.text.is_empty()
                    && !input.modifiers.ctrl
                    && !input.modifiers.super_key
                {
                    delete_selection(&mut edited, &mut cursor, &mut anchor);
                    edited.insert_str(cursor, &input.text);
                    cursor += input.text.len();
                    anchor = cursor;
                    changed = true;
                }
                if changed && *numeric {
                    let length = edited.len();
                    edited.retain(|character| {
                        character.is_ascii_digit()
                            || matches!(character, '+' | '-' | '.' | ',' | 'e' | 'E' | ' ')
                    });
                    if edited.len() != length {
                        cursor = cursor.min(edited.len());
                        anchor = anchor.min(edited.len());
                        widget.goal_x = None;
                    }
                }
                if changed {
                    widget.goal_x = None;
                }
                widget.cursor = cursor;
                widget.anchor = anchor;
                if let Some(caret) =
                    measure.cursor_rect(&edited, &edit_style, content_width, cursor)
                {
                    if caret[0] - widget.scroll_x > content_width - 4.0 {
                        widget.scroll_x = caret[0] - content_width + 4.0;
                    } else if caret[0] < widget.scroll_x {
                        widget.scroll_x = caret[0];
                    }
                    if caret[1] + caret[3] - widget.scroll_y > content_height - 4.0 {
                        widget.scroll_y = caret[1] + caret[3] - content_height + 4.0;
                    } else if caret[1] < widget.scroll_y {
                        widget.scroll_y = caret[1];
                    }
                }
                let text_width = measure.measure(&edited, &edit_style, None).width;
                let text_height = measure
                    .measure(&edited, &edit_style, Some(content_width))
                    .height;
                let max_scroll_x = if !*multiline || edit_style.wrap == UiTextWrap::NoWrap {
                    (text_width - content_width).max(0.0)
                } else {
                    0.0
                };
                widget.scroll_x = widget.scroll_x.clamp(0.0, max_scroll_x).round();
                widget.scroll_y = widget
                    .scroll_y
                    .clamp(0.0, (text_height - content_height).max(0.0))
                    .round();
                if changed && edited != *value {
                    *value = edited.clone();
                    text_changes.push((entity, edited.clone()));
                    event = Some(UiEvent::ValueChanged {
                        entity,
                        id: id.clone(),
                        value: edited,
                    });
                }
            }
            UiWidgetSpec::Dropdown {
                options,
                selected,
                open,
            } if clicks.contains(&id) => {
                if *open {
                    let (header, header_top, list_top) = dropdown_geometry(&widget, rect.rect);
                    let on_header =
                        input.pointer.y >= header_top && input.pointer.y <= header_top + header;
                    if !on_header {
                        let row = ((input.pointer.y - list_top) / DROPDOWN_OPTION_HEIGHT).floor();
                        if row >= 0.0 && (row as usize) < widget.dropdown_visible {
                            let next = widget.dropdown_scroll + row as usize;
                            if next < options.len() && next != *selected {
                                *selected = next;
                                event = Some(UiEvent::ValueChanged {
                                    entity,
                                    id: id.clone(),
                                    value: selected.to_string(),
                                });
                            }
                        }
                    }
                    *open = false;
                    let header = widget.dropdown_header.max(20.0);
                    set_dropdown_layout(world, entity, header, 0, false);
                    widget.dropdown_scroll = 0;
                    widget.dropdown_visible = 0;
                    widget.dropdown_up = false;
                } else {
                    let header = rect.rect.height.max(20.0);
                    widget.dropdown_header = header;
                    let clip = dropdown_clip_rect(world, entity, rect.rect);
                    let needed = options.len() as f32 * DROPDOWN_OPTION_HEIGHT;
                    let below = (clip.y + clip.height - (rect.rect.y + header)).max(0.0);
                    let above = (rect.rect.y - clip.y).max(0.0);
                    let up =
                        dropdown_can_flip(world, entity) && below + 0.5 < needed && above > below;
                    let available = (if up { above } else { below } - 2.0).max(0.0);
                    let visible = if options.is_empty() {
                        0
                    } else {
                        ((available / DROPDOWN_OPTION_HEIGHT).floor() as usize)
                            .max(1)
                            .min(options.len())
                    };
                    let scroll = (*selected)
                        .saturating_sub(visible / 2)
                        .min(options.len().saturating_sub(visible));
                    widget.dropdown_up = up;
                    widget.dropdown_visible = visible;
                    widget.dropdown_scroll = scroll;
                    *open = true;
                    set_dropdown_layout(world, entity, header, visible, up);
                }
            }
            UiWidgetSpec::Dropdown { options, open, .. } => {
                let popup_width = dropdown_extras.as_ref().map_or(rect.rect.width, |extras| {
                    extras.popup_width(rect.rect.width)
                });
                let pointer_inside = input.pointer.x >= rect.rect.x
                    && input.pointer.x <= rect.rect.x + popup_width
                    && input.pointer.y >= rect.rect.y
                    && input.pointer.y <= rect.rect.y + rect.rect.height;
                if *open
                    && input.primary_pressed
                    && (pointer_target != Some(entity) || !pointer_inside)
                {
                    *open = false;
                    let header = widget.dropdown_header.max(20.0);
                    set_dropdown_layout(world, entity, header, 0, false);
                    widget.dropdown_scroll = 0;
                    widget.dropdown_visible = 0;
                    widget.dropdown_up = false;
                }
                widget.hovered_option = if *open {
                    let (header, header_top, list_top) = dropdown_geometry(&widget, rect.rect);
                    let on_header =
                        input.pointer.y >= header_top && input.pointer.y <= header_top + header;
                    let row = ((input.pointer.y - list_top) / DROPDOWN_OPTION_HEIGHT).floor();
                    (!on_header && row >= 0.0 && (row as usize) < widget.dropdown_visible)
                        .then_some(widget.dropdown_scroll + row as usize)
                        .filter(|index| *index < options.len())
                } else {
                    None
                };
                if *open && input.wheel.y != 0.0 && pointer_inside {
                    let direction = if input.wheel.y > 0.0 { 1 } else { -1 };
                    let max = options.len().saturating_sub(widget.dropdown_visible);
                    let next = (widget.dropdown_scroll as isize + direction).clamp(0, max as isize)
                        as usize;
                    if next != widget.dropdown_scroll {
                        widget.dropdown_scroll = next;
                        widget.hovered_option = None;
                        mark_dirty(world, entity, UiDirty::PAINT);
                    }
                }
            }
            UiWidgetSpec::RadioGroup {
                options,
                selected,
                horizontal,
            } if clicks.contains(&id) => {
                if !options.is_empty() {
                    let index = if *horizontal {
                        ((input.pointer.x - rect.rect.x) / (rect.rect.width / options.len() as f32))
                            .floor()
                    } else {
                        ((input.pointer.y - rect.rect.y)
                            / (rect.rect.height / options.len() as f32))
                            .floor()
                    };
                    if index >= 0.0 && (index as usize) < options.len() {
                        *selected = index as usize;
                        event = Some(UiEvent::ValueChanged {
                            entity,
                            id: id.clone(),
                            value: selected.to_string(),
                        });
                    }
                }
            }
            UiWidgetSpec::Tabs {
                tabs,
                active,
                contents,
            } if clicks.contains(&id) => {
                if !tabs.is_empty() && rect.rect.width > 0.0 {
                    let width = rect.rect.width / tabs.len() as f32;
                    let index = ((input.pointer.x - rect.rect.x) / width).floor();
                    let dock_strip = world
                        .get_component_store::<crate::dock::UiDockStrip>()
                        .is_some_and(|store| store.get_component(entity.index).is_some());
                    let on_close = dock_strip
                        && crate::dock::tab_close_at(rect.rect, tabs.len(), input.pointer)
                            .is_some();
                    if !on_close && index >= 0.0 && (index as usize) < tabs.len() {
                        *active = index as usize;
                        sync_tab_contents(world, contents, *active);
                    }
                }
            }
            UiWidgetSpec::Tabs {
                active, contents, ..
            } => {
                sync_tab_contents(world, contents, *active);
            }
            UiWidgetSpec::Collapsible { open, content } if clicks.contains(&id) => {
                *open = !*open;
                if let Some(content) = content {
                    set_content_visible(world, content.clone(), *open);
                }
            }
            UiWidgetSpec::FloatingWindow { open, .. } => {
                let docked = world
                    .get_component_store::<crate::dock::UiDocked>()
                    .is_some_and(|store| store.get_component(entity.index).is_some());
                let tabbed = world
                    .get_component_store::<crate::dock::UiDockTabbed>()
                    .is_some_and(|store| store.get_component(entity.index).is_some());
                if !docked {
                    set_entity_visible(world, entity, *open);
                }
                let title_bar = FLOATING_WINDOW_TITLE_HEIGHT;
                let resize_handle = if docked {
                    None
                } else {
                    window_resize_handle(world, &id, rect.rect, input.pointer)
                };
                // The dock lock is owned by the dock interaction pass; do not
                // start a window drag from its hit box.
                let on_dock_lock = crate::dock::dock_lock_visible(world, &id)
                    && crate::dock::dock_lock_rect(rect.rect).contains(input.pointer);
                let on_close = crate::dock::window_close_rect(rect.rect).contains(input.pointer);
                if input.primary_pressed
                    && rect.is_hit(input.pointer)
                    && top_floating == Some(entity.index)
                {
                    raise_floating(world, entity, &mut widget);
                    if let Some(handle) = resize_handle {
                        widget.resizing = true;
                        widget.resize_handle = Some(handle);
                        widget.resize_start = Some((input.pointer.x, input.pointer.y));
                        widget.resize_base = (rect.rect.width, rect.rect.height);
                        let layout = world
                            .get_component_store::<UiLayout>()
                            .and_then(|store| store.get_component(entity.index).cloned());
                        widget.resize_origin = (
                            resolve_dimension(
                                layout.as_ref().map(|layout| layout.inset.left),
                                rect.rect.x,
                            ),
                            resolve_dimension(
                                layout.as_ref().map(|layout| layout.inset.top),
                                rect.rect.y,
                            ),
                        );
                        widget.dragging = false;
                    } else if !tabbed
                        && !on_dock_lock
                        && !on_close
                        && input.pointer.y <= rect.rect.y + title_bar
                    {
                        widget.dragging = true;
                        widget.drag_start = Some((input.pointer.x, input.pointer.y));
                        let layout = world
                            .get_component_store::<UiLayout>()
                            .and_then(|store| store.get_component(entity.index).cloned());
                        widget.drag_base = (
                            resolve_dimension(
                                layout.as_ref().map(|layout| layout.inset.left),
                                rect.rect.x,
                            ),
                            resolve_dimension(
                                layout.as_ref().map(|layout| layout.inset.top),
                                rect.rect.y,
                            ),
                        );
                    }
                }
                if widget.dragging
                    && input.primary_down
                    && let Some((start_x, start_y)) = widget.drag_start
                {
                    move_widget(
                        world,
                        entity,
                        widget.drag_base.0 + input.pointer.x - start_x,
                        widget.drag_base.1 + input.pointer.y - start_y,
                    );
                }
                if widget.resizing
                    && input.primary_down
                    && let Some((start_x, start_y)) = widget.resize_start
                {
                    let handle = widget.resize_handle.unwrap_or(UiResizeHandle::BottomRight);
                    let (x, y, width, height) = resized_rect(
                        handle,
                        widget.resize_origin,
                        widget.resize_base,
                        (input.pointer.x - start_x, input.pointer.y - start_y),
                    );
                    resize_widget(world, entity, x, y, width, height);
                }
                if input.primary_released
                    || (!input.primary_down && (widget.dragging || widget.resizing))
                {
                    // A lost mouse-up (focus loss, cursor grab) must not leave
                    // the window stuck to the pointer.
                    let was_interacting = widget.dragging || widget.resizing;
                    widget.dragging = false;
                    widget.drag_start = None;
                    widget.resizing = false;
                    widget.resize_handle = None;
                    widget.resize_start = None;
                    if was_interacting {
                        // The viewport clamp is skipped while the pointer owns
                        // the window. Re-run layout once the interaction ends so
                        // an off-screen position or oversize is pulled back.
                        mark_dirty(world, entity, UiDirty::LAYOUT);
                    }
                }
            }
            UiWidgetSpec::Modal { open } => {
                set_entity_visible(world, entity, *open);
                if *open {
                    focus::set_modal(world, Some(entity));
                } else if focus::modal_root(world) == Some(entity) {
                    focus::set_modal(world, None);
                }
            }
            _ => {}
        }
        changes.push((
            entity,
            UiWidget {
                spec,
                dragging: widget.dragging,
                drag_start: widget.drag_start,
                drag_base: widget.drag_base,
                cursor: widget.cursor,
                anchor: widget.anchor,
                scroll_x: widget.scroll_x,
                scroll_y: widget.scroll_y,
                goal_x: widget.goal_x,
                hovered_option: widget.hovered_option,
                text_drag: widget.text_drag,
                numeric_drag_moved: widget.numeric_drag_moved,
                resizing: widget.resizing,
                resize_handle: widget.resize_handle,
                resize_start: widget.resize_start,
                resize_base: widget.resize_base,
                resize_origin: widget.resize_origin,
                raise: widget.raise,
                dropdown_scroll: widget.dropdown_scroll,
                dropdown_header: widget.dropdown_header,
                dropdown_up: widget.dropdown_up,
                dropdown_visible: widget.dropdown_visible,
            },
            event,
        ));
    }

    for (entity, widget, event) in changes {
        if let Some(store) = world.get_component_store_mut::<UiWidget>() {
            let store = store.get_mut_store();
            if let Some(current) = store.get_component_mut(entity.index) {
                current.spec = widget.spec;
                current.dragging = widget.dragging;
                current.drag_start = widget.drag_start;
                current.drag_base = widget.drag_base;
                current.cursor = widget.cursor;
                current.anchor = widget.anchor;
                current.scroll_x = widget.scroll_x;
                current.scroll_y = widget.scroll_y;
                current.goal_x = widget.goal_x;
                current.hovered_option = widget.hovered_option;
                current.text_drag = widget.text_drag;
                current.resizing = widget.resizing;
                current.resize_handle = widget.resize_handle;
                current.resize_start = widget.resize_start;
                current.resize_base = widget.resize_base;
                current.resize_origin = widget.resize_origin;
                current.raise = widget.raise;
                current.dropdown_scroll = widget.dropdown_scroll;
                current.dropdown_header = widget.dropdown_header;
                current.dropdown_up = widget.dropdown_up;
                current.dropdown_visible = widget.dropdown_visible;
            }
        }
        if let Some(event) = event
            && let Some(mut events) = world.get_resource_mut::<Events<UiEvent>>()
        {
            events.send(event);
        }
    }
    for (entity, value) in text_changes {
        let _ = world.attach_component(&entity, UiText { value });
        mark_dirty(world, entity, UiDirty::TEXT | UiDirty::LAYOUT);
    }
}

fn set_content_visible(world: &mut World, id: UiId, visible: bool) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id))
    else {
        return;
    };
    set_entity_visible(world, entity, visible);
}

fn sync_tab_contents(world: &mut World, contents: &[UiId], active: usize) {
    for (index, id) in contents.iter().enumerate() {
        set_content_visible(world, id.clone(), index == active);
    }
}

fn set_entity_visible(world: &mut World, entity: Entity, visible: bool) {
    let Some(mut style) = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    if style.visible == Some(visible) {
        return;
    }
    style.visible = Some(visible);
    let _ = world.attach_component(&entity, style);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

/// Row height of one option in an open dropdown.
const DROPDOWN_OPTION_HEIGHT: f32 = 32.0;
/// Edge length of thumbnail images in dropdown rows and headers.
const DROPDOWN_THUMBNAIL_SIZE: f32 = 22.0;

/// Visual and image metadata attached to a dropdown node.
///
/// `UiWidgetSpec::Dropdown` only carries option labels; this optional
/// companion component widens the open popup and supplies per-option image
/// keys (registered with the UI renderer) so texture pickers can show
/// thumbnails both while browsing and in the closed header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiDropdownExtras {
    /// Minimum open-popup width in logical pixels; the header width is used
    /// when this is absent or smaller.
    pub popup_width: Option<f32>,
    /// Optional texture key per option, aligned with the dropdown options.
    pub images: Vec<Option<String>>,
    /// Optional short header labels per option; open-popup rows keep using
    /// the full option labels.
    pub header_labels: Vec<Option<String>>,
    /// Whether the closed header draws selected-option thumbnails.
    pub show_header_image: bool,
}

impl UiDropdownExtras {
    /// Width of the open option list, never narrower than the header.
    pub fn popup_width(&self, header_width: f32) -> f32 {
        self.popup_width
            .map(|width| width.max(header_width))
            .unwrap_or(header_width)
    }
}

/// Header height, header top, and option-list top for a dropdown.
///
/// An open dropdown is laid out as `[option list][header]` when flipped above
/// the widget and as `[header][option list]` otherwise. The node rect already
/// includes the relative offset used for the flipped case.
fn dropdown_geometry(widget: &UiWidget, rect: UiRect) -> (f32, f32, f32) {
    let header = if widget.dropdown_header > 0.0 {
        widget.dropdown_header
    } else {
        rect.height.max(20.0)
    };
    let list = widget.dropdown_visible as f32 * DROPDOWN_OPTION_HEIGHT;
    if widget.dropdown_up {
        (header, rect.y + list, rect.y)
    } else {
        (header, rect.y, rect.y + header)
    }
}

/// The rect an open dropdown may use: the nearest scroll viewport, or the
/// topmost ancestor window/view.
fn dropdown_clip_rect(world: &World, entity: Entity, fallback: UiRect) -> UiRect {
    let nodes = world.get_component_store::<UiNode>();
    let computed = world.get_component_store::<UiComputed>();
    let scrolls = world.get_component_store::<UiScroll>();
    let mut current = nodes
        .as_ref()
        .and_then(|store| store.get_component(entity.index))
        .and_then(|node| node.parent);
    let mut outermost = fallback;
    while let Some(candidate) = current {
        if let Some(rect) = computed
            .as_ref()
            .and_then(|store| store.get_component(candidate.index))
        {
            outermost = rect.rect;
            if scrolls
                .as_ref()
                .is_some_and(|store| store.get_component(candidate.index).is_some())
            {
                return rect.rect;
            }
        }
        current = nodes
            .as_ref()
            .and_then(|store| store.get_component(candidate.index))
            .and_then(|node| node.parent);
    }
    outermost
}

fn dropdown_can_flip(world: &World, entity: Entity) -> bool {
    world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .is_some_and(|layout| layout.position == UiPosition::Relative)
}

fn set_dropdown_layout(world: &mut World, entity: Entity, header: f32, visible: usize, up: bool) {
    let Some(mut layout) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    let list = visible as f32 * DROPDOWN_OPTION_HEIGHT;
    layout.height = UiDimension::Length(header + list);
    layout.margin.bottom = UiDimension::Length(-list);
    layout.inset.top = UiDimension::Length(if up { -list } else { 0.0 });
    let _ = world.attach_component(&entity, layout);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

fn resolve_dimension(value: Option<UiDimension>, fallback: f32) -> f32 {
    match value {
        Some(UiDimension::Length(value)) => value,
        Some(UiDimension::Percent(value)) => fallback * value / 100.0,
        _ => fallback,
    }
}

fn move_widget(world: &mut World, entity: Entity, x: f32, y: f32) {
    let Some(mut layout) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    layout.position = UiPosition::Absolute;
    layout.inset.left = UiDimension::Length(x);
    layout.inset.top = UiDimension::Length(y);
    let _ = world.attach_component(&entity, layout);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

/// The highest floating window whose visible rect contains `point`.
///
/// Hovering overlapping windows must target exactly one of them; otherwise
/// every window under the pointer starts dragging on the same press.
fn top_floating_at(world: &World, point: crate::geometry::UiPoint) -> Option<usize> {
    let computed = world.get_component_store::<UiComputed>()?;
    let widgets = world.get_component_store::<UiWidget>()?;
    let mut best: Option<(i32, usize)> = None;
    for entity in world.entities() {
        let Some(rect) = computed.get_component(entity.index) else {
            continue;
        };
        if !rect.is_hit(point) {
            continue;
        }
        let Some(widget) = widgets.get_component(entity.index) else {
            continue;
        };
        if !matches!(widget.spec, UiWidgetSpec::FloatingWindow { .. }) {
            continue;
        }
        let key = (rect.z_index, entity.index);
        if best.is_none_or(|best| key > best) {
            best = Some(key);
        }
    }
    best.map(|(_, index)| index)
}

fn raise_floating(world: &mut World, entity: Entity, widget: &mut UiWidget) {
    let next = next_raise_order(world, widget.raise);
    if widget.raise != next {
        widget.raise = next;
        mark_dirty(world, entity, UiDirty::LAYOUT);
    }
}

fn next_raise_order(world: &mut World, current: i32) -> i32 {
    if let Some(mut order) = world.get_resource_mut::<UiWindowOrder>() {
        order.next = order.next.saturating_add(10_000);
        order.next
    } else {
        current.saturating_add(10_000)
    }
}

/// Raises a floating window above the other floating windows and returns
/// whether `id` names a floating window.
///
/// This is intended for programmatic focus, such as opening a dialog from a
/// menu or toolbar button. It does not change dock state.
pub fn raise_window(world: &mut World, id: &UiId) -> bool {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(id))
    else {
        return false;
    };
    let Some(mut widget) = world
        .get_component_store::<UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return false;
    };
    if !matches!(widget.spec, UiWidgetSpec::FloatingWindow { .. }) {
        return false;
    }
    let next = next_raise_order(world, widget.raise);
    if widget.raise != next {
        widget.raise = next;
        let _ = world.attach_component(&entity, widget);
        mark_dirty(world, entity, UiDirty::LAYOUT);
    }
    true
}

/// The resize handle at `point`, if it falls inside a floating window's edge
/// band or corner zone.
fn resize_handle_at(rect: UiRect, point: crate::geometry::UiPoint) -> Option<UiResizeHandle> {
    if !rect.contains(point) {
        return None;
    }
    let from_left = point.x - rect.x;
    let from_right = rect.x + rect.width - point.x;
    let from_top = point.y - rect.y;
    let from_bottom = rect.y + rect.height - point.y;
    let corner = FLOATING_WINDOW_RESIZE_CORNER;
    let edge = FLOATING_WINDOW_RESIZE_EDGE;

    if from_left <= corner && from_top <= corner {
        Some(UiResizeHandle::TopLeft)
    } else if from_right <= corner && from_top <= corner {
        Some(UiResizeHandle::TopRight)
    } else if from_left <= corner && from_bottom <= corner {
        Some(UiResizeHandle::BottomLeft)
    } else if from_right <= corner && from_bottom <= corner {
        Some(UiResizeHandle::BottomRight)
    } else if from_left <= edge {
        Some(UiResizeHandle::Left)
    } else if from_right <= edge {
        Some(UiResizeHandle::Right)
    } else if from_top <= edge {
        Some(UiResizeHandle::Top)
    } else if from_bottom <= edge {
        Some(UiResizeHandle::Bottom)
    } else {
        None
    }
}

/// Resize handle under `point` for a free-floating window.
///
/// Docked windows are sized by the dock tree, and title-bar buttons keep their
/// own hit boxes so they do not turn into resize handles.
pub(crate) fn window_resize_handle(
    world: &World,
    window: &UiId,
    rect: UiRect,
    point: crate::geometry::UiPoint,
) -> Option<UiResizeHandle> {
    if crate::dock::is_docked_window(world, window) {
        return None;
    }
    if crate::dock::window_close_rect(rect).contains(point) {
        return None;
    }
    if crate::dock::dock_lock_visible(world, window)
        && crate::dock::dock_lock_rect(rect).contains(point)
    {
        return None;
    }
    resize_handle_at(rect, point)
}

/// New `(x, y, width, height)` for a floating-window resize drag.
fn resized_rect(
    handle: UiResizeHandle,
    origin: (f32, f32),
    size: (f32, f32),
    delta: (f32, f32),
) -> (f32, f32, f32, f32) {
    let (mut x, mut y) = origin;
    let (mut width, mut height) = size;

    if handle.moves_left() {
        let right = origin.0 + size.0;
        x = (origin.0 + delta.0).min(right - MIN_FLOATING_WINDOW_WIDTH);
        width = (right - x).max(MIN_FLOATING_WINDOW_WIDTH);
    } else if handle.moves_right() {
        width = (size.0 + delta.0).max(MIN_FLOATING_WINDOW_WIDTH);
    }

    if handle.moves_top() {
        let bottom = origin.1 + size.1;
        y = (origin.1 + delta.1).min(bottom - MIN_FLOATING_WINDOW_HEIGHT);
        height = (bottom - y).max(MIN_FLOATING_WINDOW_HEIGHT);
    } else if handle.moves_bottom() {
        height = (size.1 + delta.1).max(MIN_FLOATING_WINDOW_HEIGHT);
    }

    (x, y, width, height)
}

/// Cursor for the floating-window resize currently in progress, if any.
pub(crate) fn active_resize_cursor(world: &World) -> Option<UiCursorIcon> {
    let widgets = world.get_component_store::<UiWidget>()?;
    for entity in world.entities() {
        let Some(widget) = widgets.get_component(entity.index) else {
            continue;
        };
        if widget.resizing && matches!(widget.spec, UiWidgetSpec::FloatingWindow { .. }) {
            return widget.resize_handle.map(UiResizeHandle::cursor);
        }
    }
    None
}

/// Topmost free-floating window under `point`.
///
/// Docked windows are left out: the dock tree owns their geometry, and dock
/// splitters under a docked leaf still handle presses.
pub(crate) fn free_floating_at(
    world: &World,
    point: crate::geometry::UiPoint,
) -> Option<(UiId, UiRect)> {
    let index = top_floating_at(world, point)?;
    let rect = world
        .get_component_store::<UiComputed>()
        .and_then(|store| store.get_component(index).map(|computed| computed.rect))?;
    let id = world
        .get_component_store::<UiNode>()
        .and_then(|store| store.get_component(index).map(|node| node.id.clone()))?;
    (!crate::dock::is_docked_window(world, &id)).then_some((id, rect))
}

/// Cursor for the edge or corner of the topmost free-floating window under
/// `point`, if that point is a resize handle.
pub(crate) fn hover_resize_cursor(
    world: &World,
    point: crate::geometry::UiPoint,
) -> Option<UiCursorIcon> {
    let (id, rect) = free_floating_at(world, point)?;
    window_resize_handle(world, &id, rect, point).map(UiResizeHandle::cursor)
}

fn resize_widget(world: &mut World, entity: Entity, x: f32, y: f32, width: f32, height: f32) {
    let Some(mut layout) = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(entity.index).cloned())
    else {
        return;
    };
    layout.position = UiPosition::Absolute;
    layout.inset.left = UiDimension::Length(x);
    layout.inset.top = UiDimension::Length(y);
    layout.width = UiDimension::Length(width.max(MIN_FLOATING_WINDOW_WIDTH));
    layout.height = UiDimension::Length(height.max(MIN_FLOATING_WINDOW_HEIGHT));
    let _ = world.attach_component(&entity, layout);
    mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
}

/// Appends widget-specific paint commands after the generic draw list.
pub fn append_widget_commands(world: &World, draw: &mut UiDrawList) {
    let Some(widgets) = world.get_component_store::<UiWidget>() else {
        return;
    };
    let computed = world.get_component_store::<UiComputed>();
    let styles = world.get_component_store::<UiResolvedStyle>();
    let nodes = world.get_component_store::<crate::node::UiNode>();
    let pointer = world
        .get_resource::<UiInputState>()
        .map(|input| input.pointer);
    let themes = world.get_resource::<UiThemes>();
    let theme = themes.as_deref();
    let dropdown_extras = world.get_component_store::<UiDropdownExtras>();

    for entity in world.entities() {
        let Some(widget) = widgets.get_component(entity.index) else {
            continue;
        };
        let Some(rect) = computed
            .as_ref()
            .and_then(|store| store.get_component(entity.index).copied())
        else {
            continue;
        };
        if !rect.visible {
            continue;
        }
        let style = styles
            .as_ref()
            .and_then(|store| store.get_component(entity.index).cloned())
            .unwrap_or_default();
        let clip = rect.clip;
        match &widget.spec {
            UiWidgetSpec::Toggle { on } => {
                let track_w = 40.0;
                let track_h = 22.0;
                let track = UiRect::new(
                    rect.rect.x + (rect.rect.width - track_w).max(0.0) * 0.5,
                    rect.rect.y + (rect.rect.height - track_h).max(0.0) * 0.5,
                    track_w,
                    track_h,
                );
                let fill = if *on {
                    token_color(theme, "accent", [0.20, 0.62, 0.44, 1.0])
                } else {
                    token_color(theme, "border", [0.22, 0.25, 0.32, 1.0])
                };
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: track,
                    color: fill,
                    radius: [11.0; 4],
                    clip,
                });
                let knob_x = if *on { track.x + 22.0 } else { track.x + 2.0 };
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: UiRect::new(knob_x, track.y + 2.0, 18.0, 18.0),
                    color: token_color(theme, "surface", [0.94, 0.96, 1.0, 1.0]),
                    radius: [9.0; 4],
                    clip,
                });
            }
            UiWidgetSpec::Checkbox { checked } => {
                let box_size = 18.0;
                let box_rect = UiRect::new(
                    rect.rect.x + (rect.rect.width - box_size).max(0.0) * 0.5,
                    rect.rect.y + (rect.rect.height - box_size).max(0.0) * 0.5,
                    box_size,
                    box_size,
                );
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: box_rect,
                    color: token_color(theme, "surface_alt", [0.12, 0.14, 0.19, 1.0]),
                    radius: [4.0; 4],
                    clip,
                });
                draw.commands.push(UiDrawCommand::Border {
                    entity,
                    rect: box_rect,
                    width: 1.0,
                    color: token_color(theme, "border", [0.40, 0.45, 0.55, 1.0]),
                    radius: [4.0; 4],
                    clip,
                });
                if *checked {
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: UiRect::new(
                            box_rect.x + 4.0,
                            box_rect.y + 4.0,
                            box_rect.width - 8.0,
                            box_rect.height - 8.0,
                        ),
                        color: token_color(theme, "accent", [0.30, 0.75, 0.52, 1.0]),
                        radius: [2.0; 4],
                        clip,
                    });
                }
            }
            UiWidgetSpec::Slider { value, min, max } => {
                let t = ((*value - *min) / (*max - *min).max(f32::EPSILON)).clamp(0.0, 1.0);
                let track = UiRect::new(
                    rect.rect.x,
                    rect.rect.y + rect.rect.height * 0.5 - 3.0,
                    rect.rect.width,
                    6.0,
                );
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: track,
                    color: token_color(theme, "border", [0.20, 0.23, 0.30, 1.0]),
                    radius: [3.0; 4],
                    clip,
                });
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: UiRect {
                        x: track.x,
                        y: track.y,
                        width: track.width * t,
                        height: track.height,
                    },
                    color: token_color(theme, "accent", [0.26, 0.62, 0.92, 1.0]),
                    radius: [3.0; 4],
                    clip,
                });
                let knob = UiRect::new(track.x + track.width * t - 7.0, track.y - 5.0, 14.0, 16.0);
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: knob,
                    color: token_color(theme, "surface", [0.94, 0.96, 1.0, 1.0]),
                    radius: [7.0; 4],
                    clip,
                });
                draw.commands.push(UiDrawCommand::Border {
                    entity,
                    rect: knob,
                    width: 1.0,
                    color: token_color(theme, "border", [0.40, 0.45, 0.55, 1.0]),
                    radius: [7.0; 4],
                    clip,
                });
            }
            UiWidgetSpec::ProgressBar { value } => {
                let track = UiRect::new(
                    rect.rect.x,
                    rect.rect.y + rect.rect.height * 0.5 - 4.0,
                    rect.rect.width,
                    8.0,
                );
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: track,
                    color: token_color(theme, "border", [0.18, 0.21, 0.28, 1.0]),
                    radius: [4.0; 4],
                    clip,
                });
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: UiRect {
                        x: track.x,
                        y: track.y,
                        width: track.width * value.clamp(0.0, 1.0),
                        height: track.height,
                    },
                    color: token_color(theme, "accent", [0.30, 0.70, 0.50, 1.0]),
                    radius: [4.0; 4],
                    clip,
                });
            }
            UiWidgetSpec::Dropdown {
                options,
                selected,
                open,
            } => {
                let extras = dropdown_extras
                    .as_ref()
                    .and_then(|store| store.get_component(entity.index));
                let popup_width = extras.map_or(rect.rect.width, |extras| {
                    extras.popup_width(rect.rect.width)
                });
                let option_image = |index: usize| -> Option<&str> {
                    extras
                        .and_then(|extras| extras.images.get(index))
                        .and_then(|image| image.as_deref())
                };
                // Dropdowns are often unstyled or translucent. Give the header
                // and the open option list an opaque surface so later content
                // cannot bleed through the popup.
                let popup_color = style
                    .background
                    .filter(|color| color[3] >= 0.99)
                    .unwrap_or_else(|| token_color(theme, "surface", [0.085, 0.10, 0.14, 1.0]));
                if style.background.is_none_or(|color| color[3] < 0.99) {
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: rect.rect,
                        color: popup_color,
                        radius: [6.0; 4],
                        clip,
                    });
                }

                let (header, header_top, list_top) = dropdown_geometry(widget, rect.rect);
                let visible = widget.dropdown_visible.min(options.len());
                let text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
                if *open && visible > 0 {
                    let popup = UiRect::new(
                        rect.rect.x,
                        list_top,
                        popup_width,
                        visible as f32 * DROPDOWN_OPTION_HEIGHT,
                    );
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: popup,
                        color: popup_color,
                        radius: [0.0, 0.0, 6.0, 6.0],
                        clip,
                    });
                    draw.commands.push(UiDrawCommand::Border {
                        entity,
                        rect: popup,
                        width: 1.0,
                        color: style.border.as_ref().map_or_else(
                            || token_color(theme, "border", [0.22, 0.25, 0.33, 1.0]),
                            |border| border.color,
                        ),
                        radius: [0.0, 0.0, 6.0, 6.0],
                        clip,
                    });
                    for row in 0..visible {
                        let index = widget.dropdown_scroll + row;
                        let Some(option) = options.get(index) else {
                            continue;
                        };
                        let y = list_top + row as f32 * DROPDOWN_OPTION_HEIGHT;
                        if index == *selected || Some(index) == widget.hovered_option {
                            let color = if Some(index) == widget.hovered_option {
                                with_alpha(
                                    token_color(theme, "accent_hover", [0.34, 0.70, 0.98, 1.0]),
                                    0.38,
                                )
                            } else {
                                with_alpha(
                                    token_color(theme, "accent", [0.26, 0.62, 0.92, 1.0]),
                                    0.28,
                                )
                            };
                            draw.commands.push(UiDrawCommand::Rect {
                                entity,
                                rect: UiRect::new(
                                    rect.rect.x,
                                    y,
                                    popup_width,
                                    DROPDOWN_OPTION_HEIGHT - 2.0,
                                ),
                                color,
                                radius: [3.0; 4],
                                clip,
                            });
                        }
                        let mut text_x = rect.rect.x + 10.0;
                        if let Some(texture) = option_image(index) {
                            let thumb = UiRect::new(
                                rect.rect.x + 8.0,
                                y + (DROPDOWN_OPTION_HEIGHT - DROPDOWN_THUMBNAIL_SIZE) * 0.5,
                                DROPDOWN_THUMBNAIL_SIZE,
                                DROPDOWN_THUMBNAIL_SIZE,
                            );
                            draw.commands.push(UiDrawCommand::Rect {
                                entity,
                                rect: thumb,
                                color: token_color(theme, "bg", [0.045, 0.052, 0.075, 1.0]),
                                radius: [3.0; 4],
                                clip,
                            });
                            draw.commands.push(UiDrawCommand::Image {
                                entity,
                                rect: thumb,
                                texture: texture.to_string(),
                                tint: [1.0; 4],
                                uv: [0.0, 0.0, 1.0, 1.0],
                                nine_slice: None,
                                clip,
                            });
                            draw.commands.push(UiDrawCommand::Border {
                                entity,
                                rect: thumb,
                                width: 1.0,
                                color: token_color(theme, "border", [0.30, 0.34, 0.42, 1.0]),
                                radius: [3.0; 4],
                                clip,
                            });
                            text_x += DROPDOWN_THUMBNAIL_SIZE + 6.0;
                        }
                        draw.commands.push(UiDrawCommand::Text {
                            entity,
                            rect: UiRect::new(
                                text_x,
                                y + 4.0,
                                (rect.rect.x + popup_width - text_x - 10.0).max(0.0),
                                22.0,
                            ),
                            text: option.clone(),
                            style: text_style.clone(),
                            caret: None,
                            selection: None,
                            clip,
                        });
                    }
                    let hint = token_color(theme, "text_muted", [0.78, 0.82, 0.92, 1.0]);
                    if widget.dropdown_scroll > 0 {
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: UiRect::new(
                                popup.x + popup.width * 0.35,
                                list_top + 1.0,
                                popup.width * 0.3,
                                2.0,
                            ),
                            color: hint,
                            radius: [1.0; 4],
                            clip,
                        });
                    }
                    if widget.dropdown_scroll + visible < options.len() {
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: UiRect::new(
                                popup.x + popup.width * 0.35,
                                list_top + popup.height - 3.0,
                                popup.width * 0.3,
                                2.0,
                            ),
                            color: hint,
                            radius: [1.0; 4],
                            clip,
                        });
                    }
                }

                let arrow = UiRect::new(
                    rect.rect.x + rect.rect.width - 22.0,
                    header_top + header * 0.5 - 4.0,
                    8.0,
                    8.0,
                );
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: arrow,
                    color: token_color(theme, "text_muted", [0.78, 0.82, 0.92, 1.0]),
                    radius: [2.0; 4],
                    clip,
                });
                if let Some(option) = options.get(*selected) {
                    let line_height = text_style.line_height.unwrap_or(text_style.size * 1.25);
                    let mut text_x = rect.rect.x + 10.0;
                    let show_header_image = extras.is_some_and(|extras| extras.show_header_image);
                    if show_header_image && let Some(texture) = option_image(*selected) {
                        let size = 20.0_f32;
                        let thumb = UiRect::new(
                            rect.rect.x + 7.0,
                            header_top + (header - size) * 0.5,
                            size,
                            size,
                        );
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: thumb,
                            color: token_color(theme, "bg", [0.045, 0.052, 0.075, 1.0]),
                            radius: [3.0; 4],
                            clip,
                        });
                        draw.commands.push(UiDrawCommand::Image {
                            entity,
                            rect: thumb,
                            texture: texture.to_string(),
                            tint: [1.0; 4],
                            uv: [0.0, 0.0, 1.0, 1.0],
                            nine_slice: None,
                            clip,
                        });
                        draw.commands.push(UiDrawCommand::Border {
                            entity,
                            rect: thumb,
                            width: 1.0,
                            color: token_color(theme, "border", [0.30, 0.34, 0.42, 1.0]),
                            radius: [3.0; 4],
                            clip,
                        });
                        text_x += size + 10.0;
                    }
                    let header_text = extras
                        .and_then(|extras| extras.header_labels.get(*selected))
                        .and_then(|label| label.as_deref())
                        .unwrap_or(option);
                    draw.commands.push(UiDrawCommand::Text {
                        entity,
                        rect: UiRect::new(
                            text_x,
                            header_top + ((header - line_height) * 0.5).max(0.0),
                            (rect.rect.x + rect.rect.width - text_x - 24.0).max(0.0),
                            20.0,
                        ),
                        text: header_text.to_string(),
                        style: text_style.clone(),
                        caret: None,
                        selection: None,
                        clip,
                    });
                }
            }
            UiWidgetSpec::RadioGroup {
                options,
                selected,
                horizontal,
            } => {
                let text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
                let count = options.len().max(1) as f32;
                let (cell_w, cell_h) = if *horizontal {
                    (rect.content.width / count, rect.content.height)
                } else {
                    (rect.content.width, rect.content.height / count)
                };
                for (index, option) in options.iter().enumerate() {
                    let x = if *horizontal {
                        rect.content.x + index as f32 * cell_w
                    } else {
                        rect.content.x
                    };
                    let y = if *horizontal {
                        rect.content.y
                    } else {
                        rect.content.y + index as f32 * cell_h
                    };
                    let circle = UiRect::new(x + 2.0, y + (cell_h - 14.0) * 0.5, 14.0, 14.0);
                    draw.commands.push(UiDrawCommand::Border {
                        entity,
                        rect: circle,
                        width: 1.0,
                        color: token_color(theme, "border", [0.4, 0.45, 0.55, 1.0]),
                        radius: [7.0; 4],
                        clip,
                    });
                    if index == *selected {
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: UiRect::new(circle.x + 4.0, circle.y + 4.0, 6.0, 6.0),
                            color: token_color(theme, "accent", [0.26, 0.62, 0.92, 1.0]),
                            radius: [3.0; 4],
                            clip,
                        });
                    }
                    draw.commands.push(UiDrawCommand::Text {
                        entity,
                        rect: UiRect::new(x + 22.0, y + (cell_h - 16.0) * 0.5, cell_w - 24.0, 16.0),
                        text: option.clone(),
                        style: text_style.clone(),
                        caret: None,
                        selection: None,
                        clip,
                    });
                }
            }
            UiWidgetSpec::ListBox { items, selected } => {
                let text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
                for (index, item) in items.iter().take(12).enumerate() {
                    let y = rect.content.y + index as f32 * 22.0;
                    if y > rect.content.y + rect.content.height {
                        break;
                    }
                    if index == *selected {
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: UiRect::new(rect.content.x, y, rect.content.width, 20.0),
                            color: with_alpha(
                                token_color(theme, "accent", [0.26, 0.62, 0.92, 1.0]),
                                0.28,
                            ),
                            radius: [3.0; 4],
                            clip,
                        });
                    }
                    draw.commands.push(UiDrawCommand::Text {
                        entity,
                        rect: UiRect::new(
                            rect.content.x + 6.0,
                            y + 1.0,
                            rect.content.width - 12.0,
                            20.0,
                        ),
                        text: item.clone(),
                        style: text_style.clone(),
                        caret: None,
                        selection: None,
                        clip,
                    });
                }
            }
            UiWidgetSpec::Tabs { tabs, active, .. } => {
                if tabs.is_empty() || rect.rect.width <= 0.0 {
                    continue;
                }
                let tab_width = rect.rect.width / tabs.len() as f32;
                draw.commands.push(UiDrawCommand::Line {
                    entity,
                    rect: UiRect::new(
                        rect.rect.x,
                        rect.rect.y + rect.rect.height - 2.0,
                        rect.rect.width,
                        2.0,
                    ),
                    color: token_color(theme, "border", [0.28, 0.31, 0.40, 1.0]),
                    clip,
                });
                let active_rect = UiRect::new(
                    rect.rect.x + *active as f32 * tab_width,
                    rect.rect.y + rect.rect.height - 3.0,
                    tab_width,
                    3.0,
                );
                draw.commands.push(UiDrawCommand::Line {
                    entity,
                    rect: active_rect,
                    color: token_color(theme, "accent", [0.30, 0.68, 0.96, 1.0]),
                    clip,
                });
                let text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
                let dock_strip = world
                    .get_component_store::<crate::dock::UiDockStrip>()
                    .is_some_and(|store| store.get_component(entity.index).is_some());
                for (index, tab) in tabs.iter().enumerate() {
                    let close = dock_strip
                        .then(|| crate::dock::tab_close_rect(rect.rect, tabs.len(), index))
                        .flatten();
                    let reserve = if close.is_some() {
                        crate::dock::TAB_CLOSE_SLOT
                    } else {
                        0.0
                    };
                    draw.commands.push(UiDrawCommand::Text {
                        entity,
                        rect: UiRect::new(
                            rect.rect.x + index as f32 * tab_width + 6.0,
                            rect.content.y + (rect.content.height - 22.0).max(0.0) * 0.5,
                            (tab_width - 12.0 - reserve).max(0.0),
                            rect.content.height,
                        ),
                        text: tab.clone(),
                        style: text_style.clone(),
                        caret: None,
                        selection: None,
                        clip,
                    });
                    let tab_rect = UiRect::new(
                        rect.rect.x + index as f32 * tab_width,
                        rect.rect.y,
                        tab_width,
                        rect.rect.height,
                    );
                    let show_close = close.is_some()
                        && (index == *active
                            || pointer.is_some_and(|point| tab_rect.contains(point)));
                    if show_close && let Some(close_rect) = close {
                        let hovered = pointer.is_some_and(|point| close_rect.contains(point));
                        paint_close_button(
                            draw,
                            entity,
                            close_rect,
                            &text_style,
                            theme,
                            clip,
                            hovered,
                        );
                    }
                }
            }
            UiWidgetSpec::FloatingWindow { title, .. } => {
                let tabbed = world
                    .get_component_store::<crate::dock::UiDockTabbed>()
                    .is_some_and(|store| store.get_component(entity.index).is_some());
                if tabbed {
                    continue;
                }
                let dock_lock = nodes
                    .as_ref()
                    .and_then(|store| store.get_component(entity.index))
                    .map(|node| node.id.clone())
                    .filter(|id| crate::dock::dock_lock_visible(world, id))
                    .map(|id| {
                        world
                            .get_resource::<crate::dock::UiDockState>()
                            .is_some_and(|state| state.dock_locked(&id))
                    });
                let title_width = if dock_lock.is_some() {
                    rect.rect.width - 60.0
                } else {
                    rect.rect.width - 46.0
                };
                let title_style = style.text.clone().unwrap_or_else(|| default_text(theme));
                draw.commands.push(UiDrawCommand::Text {
                    entity,
                    rect: UiRect::new(rect.rect.x + 10.0, rect.rect.y + 6.0, title_width, 22.0),
                    text: title.clone(),
                    style: title_style.clone(),
                    caret: None,
                    selection: None,
                    clip,
                });
                let close_rect = crate::dock::window_close_rect(rect.rect);
                let close_hovered = pointer.is_some_and(|point| close_rect.contains(point));
                paint_close_button(
                    draw,
                    entity,
                    close_rect,
                    &title_style,
                    theme,
                    clip,
                    close_hovered,
                );
                if let Some(locked) = dock_lock {
                    let hovered = pointer.is_some_and(|point| {
                        crate::dock::dock_lock_rect(rect.rect).contains(point)
                    });
                    paint_dock_lock(draw, entity, rect.rect, theme, clip, locked, hovered);
                }
                draw.commands.push(UiDrawCommand::Line {
                    entity,
                    rect: UiRect::new(rect.rect.x, rect.rect.y + 30.0, rect.rect.width, 1.0),
                    color: token_color(theme, "border", [0.24, 0.27, 0.36, 1.0]),
                    clip,
                });
            }
            UiWidgetSpec::Sparkline { values, max } => {
                if values.is_empty() || rect.content.width <= 0.0 {
                    continue;
                }
                let max = if *max > 0.0 {
                    *max
                } else {
                    values.iter().copied().fold(0.0, f32::max).max(0.001)
                };
                let step = rect.content.width / values.len() as f32;
                let bar = (step - 1.0).clamp(1.0, 3.0);
                for (index, value) in values.iter().enumerate() {
                    let height = (value / max).clamp(0.0, 1.0) * rect.content.height;
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: UiRect::new(
                            rect.content.x + index as f32 * step + (step - bar).max(0.0) * 0.5,
                            rect.content.y + rect.content.height - height,
                            bar,
                            height,
                        ),
                        color: token_color(theme, "accent", [0.30, 0.70, 0.96, 1.0]),
                        radius: [0.0; 4],
                        clip,
                    });
                }
            }
            UiWidgetSpec::Graph {
                series,
                max,
                style: graph_style,
                y_labels,
                x_labels,
            } => {
                let samples = series
                    .iter()
                    .map(|series| series.values.len())
                    .max()
                    .unwrap_or(0);
                if samples == 0 || rect.content.width <= 0.0 || rect.content.height <= 0.0 {
                    continue;
                }

                let peak = series
                    .iter()
                    .flat_map(|series| series.values.iter().copied())
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .fold(0.0f32, f32::max);
                let max = if max.is_finite() && *max > 0.0 {
                    *max
                } else {
                    peak.max(0.001)
                };

                let y_gutter = if y_labels.is_empty() {
                    0.0
                } else {
                    44.0_f32.min(rect.content.width * 0.35)
                };
                let x_gutter = if x_labels.is_empty() {
                    0.0
                } else {
                    14.0_f32.min(rect.content.height * 0.25)
                };
                let plot = UiRect::new(
                    rect.content.x + y_gutter,
                    rect.content.y,
                    (rect.content.width - y_gutter).max(1.0),
                    (rect.content.height - x_gutter).max(1.0),
                );

                paint_graph_grid(draw, entity, plot, clip);

                let stacked = series.len() > 1
                    && matches!(*graph_style, UiGraphStyle::Line | UiGraphStyle::Area);
                if stacked {
                    paint_graph_stacked(
                        draw,
                        entity,
                        plot,
                        series,
                        max,
                        *graph_style == UiGraphStyle::Area,
                        clip,
                    );
                } else {
                    let bar_lanes = series
                        .iter()
                        .filter(|series| series.style.unwrap_or(*graph_style) == UiGraphStyle::Bars)
                        .count()
                        .max(1) as f32;
                    let mut bar_lane = 0usize;
                    for (series_index, series) in series.iter().enumerate() {
                        match series.style.unwrap_or(*graph_style) {
                            UiGraphStyle::Bars => {
                                paint_graph_bars(
                                    draw,
                                    entity,
                                    plot,
                                    series,
                                    series_index,
                                    bar_lane,
                                    bar_lanes,
                                    samples,
                                    max,
                                    clip,
                                );
                                bar_lane += 1;
                            }
                            UiGraphStyle::Line => paint_graph_line(
                                draw,
                                entity,
                                plot,
                                series,
                                series_index,
                                max,
                                clip,
                            ),
                            UiGraphStyle::Area => paint_graph_area(
                                draw,
                                entity,
                                plot,
                                series,
                                series_index,
                                max,
                                clip,
                            ),
                            UiGraphStyle::Scatter => paint_graph_scatter(
                                draw,
                                entity,
                                plot,
                                series,
                                series_index,
                                max,
                                clip,
                            ),
                        }
                    }
                }

                paint_graph_y_labels(
                    draw,
                    entity,
                    rect.content,
                    plot,
                    y_labels,
                    &style,
                    theme,
                    clip,
                );
                paint_graph_x_labels(draw, entity, plot, x_labels, &style, theme, clip);
            }
            UiWidgetSpec::Waveform {
                minimums,
                maximums,
                range,
            } => {
                let buckets = minimums.len().min(maximums.len());
                if buckets == 0 || rect.content.width <= 0.0 || rect.content.height <= 0.0 {
                    continue;
                }
                let range = if range.is_finite() && *range > 0.0 {
                    *range
                } else {
                    minimums
                        .iter()
                        .chain(maximums.iter())
                        .filter(|value| value.is_finite())
                        .fold(0.0_f32, |peak, value| peak.max(value.abs()))
                        .max(0.001)
                };
                let center = rect.content.y + rect.content.height * 0.5;
                let half_height = rect.content.height * 0.5;
                let step = rect.content.width / buckets as f32;
                let bar = (step - 1.0).clamp(1.0, 4.0);
                draw.commands.push(UiDrawCommand::Line {
                    entity,
                    rect: UiRect::new(rect.content.x, center, rect.content.width, 1.0),
                    color: token_color(theme, "border", [0.22, 0.25, 0.33, 1.0]),
                    clip,
                });
                let color = token_color(theme, "accent", [0.30, 0.70, 0.96, 1.0]);
                for index in 0..buckets {
                    let minimum = minimums[index];
                    let maximum = maximums[index];
                    if !minimum.is_finite() || !maximum.is_finite() {
                        continue;
                    }
                    let low = (minimum / range).clamp(-1.0, 1.0);
                    let high = (maximum / range).clamp(-1.0, 1.0);
                    let top = center - high.max(low) * half_height;
                    let bottom = center - high.min(low) * half_height;
                    let height = (bottom - top).max(if high != low { 1.0 } else { 0.0 });
                    if height <= 0.0 {
                        continue;
                    }
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: UiRect::new(
                            rect.content.x + index as f32 * step + (step - bar).max(0.0) * 0.5,
                            top,
                            bar,
                            height,
                        ),
                        color,
                        radius: [0.0; 4],
                        clip,
                    });
                }
            }
            UiWidgetSpec::Heatmap {
                columns,
                rows,
                values,
            } => {
                if *columns == 0
                    || *rows == 0
                    || rect.content.width <= 0.0
                    || rect.content.height <= 0.0
                {
                    continue;
                }
                let cell_width = rect.content.width / *columns as f32;
                let cell_height = rect.content.height / *rows as f32;
                let level = |value: f32| -> u8 {
                    (value.clamp(0.0, 1.0).mul_add(24.0, 0.5).floor()).clamp(0.0, 24.0) as u8
                };
                for row in 0..*rows {
                    let mut column = 0;
                    while column < *columns {
                        let value = values
                            .get(row * *columns + column)
                            .copied()
                            .filter(|value| value.is_finite())
                            .unwrap_or(0.0);
                        let shade = level(value);
                        let color = heatmap_color(shade as f32 / 24.0);
                        let mut run = 1;
                        while column + run < *columns {
                            let next = values
                                .get(row * *columns + column + run)
                                .copied()
                                .filter(|value| value.is_finite())
                                .unwrap_or(0.0);
                            if level(next) != shade {
                                break;
                            }
                            run += 1;
                        }
                        draw.commands.push(UiDrawCommand::Rect {
                            entity,
                            rect: UiRect::new(
                                rect.content.x + column as f32 * cell_width,
                                rect.content.y + row as f32 * cell_height,
                                cell_width * run as f32,
                                cell_height,
                            ),
                            color,
                            radius: [0.0; 4],
                            clip,
                        });
                        column += run;
                    }
                }
            }
            UiWidgetSpec::Divider => {
                draw.commands.push(UiDrawCommand::Line {
                    entity,
                    rect: UiRect::new(
                        rect.rect.x,
                        rect.rect.y + rect.rect.height * 0.5,
                        rect.rect.width,
                        1.0,
                    ),
                    color: token_color(theme, "border", [0.24, 0.27, 0.36, 1.0]),
                    clip,
                });
            }
            UiWidgetSpec::Modal { open } if *open => {
                draw.commands.push(UiDrawCommand::Rect {
                    entity,
                    rect: UiRect::new(0.0, 0.0, 10_000.0, 10_000.0),
                    color: [0.0, 0.0, 0.0, 0.55],
                    radius: [0.0; 4],
                    clip,
                });
            }
            _ => {}
        }
    }
}

fn edit_text_style(world: &World, entity: Entity) -> UiTextStyle {
    world
        .get_component_store::<UiResolvedStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|style| style.text)
        .map(|style| UiTextStyle {
            size: style.size,
            line_height: style.line_height,
            color: UiColor::Rgba(style.color),
            family: style.family,
            weight: style.weight,
            wrap: style.wrap,
            ellipsis: style.ellipsis,
            center_glyphs: style.center_glyphs,
            align: style.align,
            vertical_align: style.vertical_align,
        })
        .unwrap_or_default()
}

fn default_text(theme: Option<&UiThemes>) -> UiResolvedTextStyle {
    if let Some(themes) = theme
        && let Some(body) = themes.active.typography.get("body")
    {
        return themes.active.resolve_text(body);
    }
    UiResolvedTextStyle {
        size: 16.0,
        line_height: None,
        color: [0.90, 0.93, 1.0, 1.0],
        family: None,
        weight: 400,
        wrap: UiTextWrap::Word,
        ellipsis: false,
        center_glyphs: false,
        align: crate::style::UiTextAlign::Start,
        vertical_align: crate::style::UiTextAlign::Start,
    }
}

fn mark_dirty(world: &mut World, entity: Entity, dirty: UiDirty) {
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

fn selection_range(cursor: usize, anchor: usize) -> Option<(usize, usize)> {
    (cursor != anchor).then_some((cursor.min(anchor), cursor.max(anchor)))
}

fn delete_selection(text: &mut String, cursor: &mut usize, anchor: &mut usize) {
    if let Some((start, end)) = selection_range(*cursor, *anchor) {
        text.replace_range(start..end, "");
        *cursor = start;
        *anchor = start;
    }
}

fn prev_boundary(text: &str, index: usize) -> usize {
    text[..index.min(text.len())]
        .char_indices()
        .next_back()
        .map_or(0, |(offset, _)| offset)
}

fn next_boundary(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text[index..]
        .char_indices()
        .nth(1)
        .map_or(text.len(), |(offset, _)| index + offset)
}

fn prev_word_boundary(text: &str, cursor: usize) -> usize {
    let mut index = cursor.min(text.len());
    while index > 0 {
        let prev = prev_boundary(text, index);
        if text[prev..index].chars().all(char::is_whitespace) {
            index = prev;
        } else {
            break;
        }
    }
    while index > 0 {
        let prev = prev_boundary(text, index);
        if text[prev..index].chars().all(char::is_whitespace) {
            break;
        }
        index = prev;
    }
    index
}

fn next_word_boundary(text: &str, cursor: usize) -> usize {
    let mut index = cursor.min(text.len());
    while index < text.len() {
        let next = next_boundary(text, index);
        if text[index..next].chars().all(char::is_whitespace) {
            index = next;
        } else {
            break;
        }
    }
    while index < text.len() {
        let next = next_boundary(text, index);
        if text[index..next].chars().all(char::is_whitespace) {
            break;
        }
        index = next;
    }
    index
}

fn graph_sample_color(series: &UiGraphSeries, index: usize, series_index: usize) -> [f32; 4] {
    series
        .colors
        .get(index)
        .copied()
        .filter(|color| color[3] > 0.0)
        .unwrap_or_else(|| {
            if series.color[3] > 0.0 {
                series.color
            } else {
                graph_palette(series_index)
            }
        })
}

fn graph_sample(values: &[f32], t: f32) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    let position = t.clamp(0.0, 1.0) * values.len().saturating_sub(1) as f32;
    let index = position.floor() as usize;
    let fraction = position - index as f32;
    let first = values[index];
    let second = values[(index + 1).min(values.len() - 1)];
    match (
        first.is_finite() && first >= 0.0,
        second.is_finite() && second >= 0.0,
    ) {
        (true, true) => Some(first + (second - first) * fraction),
        (true, false) => Some(first),
        (false, true) => Some(second),
        (false, false) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_graph_bars(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    series: &UiGraphSeries,
    series_index: usize,
    lane: usize,
    lanes: f32,
    samples: usize,
    max: f32,
    clip: Option<UiRect>,
) {
    let step = content.width / samples as f32;

    for (index, value) in series.values.iter().enumerate() {
        if !value.is_finite() || *value < 0.0 {
            continue;
        }
        let height = (value / max).clamp(0.0, 1.0) * content.height;
        let group_start = content.x + index as f32 * step;
        let group_end = content.x + (index + 1) as f32 * step;
        let lane_start = group_start + (group_end - group_start) * lane as f32 / lanes;
        let lane_end = group_start + (group_end - group_start) * (lane + 1) as f32 / lanes;
        let x = lane_start.round();
        let width = (lane_end.round() - x).max(1.0);
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect: UiRect::new(x, content.y + content.height - height, width, height),
            color: graph_sample_color(series, index, series_index),
            radius: [0.0; 4],
            clip,
        });
    }
}

fn paint_graph_line(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    series: &UiGraphSeries,
    series_index: usize,
    max: f32,
    clip: Option<UiRect>,
) {
    let columns = content.width.floor() as usize;
    let mut previous_y = None;
    for column in 0..columns {
        let t = if columns > 1 {
            column as f32 / (columns - 1) as f32
        } else {
            0.0
        };
        let Some(value) = graph_sample(&series.values, t) else {
            previous_y = None;
            continue;
        };
        let y = content.y + content.height - (value / max).clamp(0.0, 1.0) * content.height;
        let top = previous_y.map_or(y, |previous: f32| previous.min(y));
        let height = previous_y.map_or(1.0, |previous: f32| (previous - y).abs().max(1.0));
        let index = ((t * series.values.len().saturating_sub(1) as f32).round() as usize)
            .min(series.values.len().saturating_sub(1));
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect: UiRect::new(content.x + column as f32, top, 1.0, height),
            color: graph_sample_color(series, index, series_index),
            radius: [0.0; 4],
            clip,
        });
        previous_y = Some(y);
    }
}

fn paint_graph_area(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    series: &UiGraphSeries,
    series_index: usize,
    max: f32,
    clip: Option<UiRect>,
) {
    let columns = content.width.floor() as usize;
    for column in 0..columns {
        let t = if columns > 1 {
            column as f32 / (columns - 1) as f32
        } else {
            0.0
        };
        let Some(value) = graph_sample(&series.values, t) else {
            continue;
        };
        let height = (value / max).clamp(0.0, 1.0) * content.height;
        let index = ((t * series.values.len().saturating_sub(1) as f32).round() as usize)
            .min(series.values.len().saturating_sub(1));
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect: UiRect::new(
                content.x + column as f32,
                content.y + content.height - height,
                1.0,
                height,
            ),
            color: with_alpha(graph_sample_color(series, index, series_index), 0.28),
            radius: [0.0; 4],
            clip,
        });
    }
    paint_graph_line(draw, entity, content, series, series_index, max, clip);
}

fn paint_graph_scatter(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    series: &UiGraphSeries,
    series_index: usize,
    max: f32,
    clip: Option<UiRect>,
) {
    let step = if series.values.len() > 1 {
        content.width / (series.values.len() - 1) as f32
    } else {
        0.0
    };
    for (index, value) in series.values.iter().enumerate() {
        if !value.is_finite() || *value < 0.0 {
            continue;
        }
        let height = (value / max).clamp(0.0, 1.0) * content.height;
        let x = content.x + index as f32 * step;
        let y = content.y + content.height - height;
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect: UiRect::new(x - 1.0, y - 1.0, 2.0, 2.0),
            color: graph_sample_color(series, index, series_index),
            radius: [1.0; 4],
            clip,
        });
    }
}

fn paint_graph_stacked(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    series: &[UiGraphSeries],
    max: f32,
    fill: bool,
    clip: Option<UiRect>,
) {
    if series.is_empty() {
        return;
    }
    let columns = content.width.floor() as usize;
    let samples = series
        .iter()
        .map(|series| series.values.len())
        .max()
        .unwrap_or(0);
    if columns == 0 || samples == 0 {
        return;
    }

    let mut previous = vec![None::<f32>; series.len()];
    for column in 0..columns {
        let t = if columns > 1 {
            column as f32 / (columns - 1) as f32
        } else {
            0.0
        };
        let sample_index = ((t * samples.saturating_sub(1) as f32).round() as usize)
            .min(samples.saturating_sub(1));
        let mut lower = 0.0f32;
        for (series_index, series) in series.iter().enumerate() {
            let value = graph_sample(&series.values, t).unwrap_or(0.0).max(0.0);
            let upper = lower + value;
            let y_lower =
                content.y + content.height - (lower / max).clamp(0.0, 1.0) * content.height;
            let y_upper =
                content.y + content.height - (upper / max).clamp(0.0, 1.0) * content.height;
            let color = if series.values.is_empty() {
                if series.color[3] > 0.0 {
                    series.color
                } else {
                    graph_palette(series_index)
                }
            } else {
                graph_sample_color(
                    series,
                    sample_index.min(series.values.len() - 1),
                    series_index,
                )
            };

            if fill {
                let top = y_lower.min(y_upper);
                let height = (y_lower - y_upper).abs();
                if height > 0.0 {
                    draw.commands.push(UiDrawCommand::Rect {
                        entity,
                        rect: UiRect::new(content.x + column as f32, top, 1.0, height),
                        color: with_alpha(color, 0.32),
                        radius: [0.0; 4],
                        clip,
                    });
                }
            }

            let (top, height) = previous[series_index].map_or((y_upper, 1.0), |previous| {
                (previous.min(y_upper), (previous - y_upper).abs().max(1.0))
            });
            draw.commands.push(UiDrawCommand::Rect {
                entity,
                rect: UiRect::new(content.x + column as f32, top, 1.0, height),
                color,
                radius: [0.0; 4],
                clip,
            });
            previous[series_index] = Some(y_upper);
            lower = upper;
        }
    }
}

fn paint_graph_grid(draw: &mut UiDrawList, entity: Entity, content: UiRect, clip: Option<UiRect>) {
    for row in 0..3 {
        let y = content.y + content.height * row as f32 * 0.5;
        draw.commands.push(UiDrawCommand::Line {
            entity,
            rect: UiRect::new(content.x, y, content.width, 1.0),
            color: [0.75, 0.80, 0.92, 0.08],
            clip,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_graph_y_labels(
    draw: &mut UiDrawList,
    entity: Entity,
    content: UiRect,
    plot: UiRect,
    labels: &[String],
    style: &UiResolvedStyle,
    theme: Option<&UiThemes>,
    clip: Option<UiRect>,
) {
    let mut text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
    text_style.size = 9.5;
    text_style.color = token_color(theme, "text_muted", [0.60, 0.64, 0.74, 1.0]);
    text_style.wrap = UiTextWrap::NoWrap;

    for (index, label) in labels.iter().take(3).enumerate() {
        let y = match index {
            0 => plot.y + plot.height - 12.0,
            1 => plot.y + plot.height * 0.5 - 5.0,
            _ => plot.y + 2.0,
        };
        draw.commands.push(UiDrawCommand::Text {
            entity,
            rect: UiRect::new(
                content.x + 2.0,
                y,
                (plot.x - content.x - 4.0).max(8.0),
                12.0,
            ),
            text: label.clone(),
            style: text_style.clone(),
            caret: None,
            selection: None,
            clip,
        });
    }
}

fn paint_graph_x_labels(
    draw: &mut UiDrawList,
    entity: Entity,
    plot: UiRect,
    labels: &[String],
    style: &UiResolvedStyle,
    theme: Option<&UiThemes>,
    clip: Option<UiRect>,
) {
    if labels.is_empty() {
        return;
    }
    let mut text_style = style.text.clone().unwrap_or_else(|| default_text(theme));
    text_style.size = 9.5;
    text_style.color = token_color(theme, "text_muted", [0.60, 0.64, 0.74, 1.0]);
    text_style.wrap = UiTextWrap::NoWrap;

    let last = (labels.len() - 1).max(1) as f32;
    for (index, label) in labels.iter().enumerate() {
        let fraction = index as f32 / last;
        let tick_x = plot.x + plot.width * fraction;
        draw.commands.push(UiDrawCommand::Line {
            entity,
            rect: UiRect::new(tick_x, plot.y + plot.height - 4.0, 1.0, 4.0),
            color: [0.75, 0.80, 0.92, 0.20],
            clip,
        });

        let label_width = 42.0_f32.min(plot.width);
        let x = (tick_x - label_width * 0.5)
            .max(plot.x)
            .min(plot.x + plot.width - label_width);
        draw.commands.push(UiDrawCommand::Text {
            entity,
            rect: UiRect::new(x, plot.y + plot.height + 1.0, label_width, 12.0),
            text: label.clone(),
            style: text_style.clone(),
            caret: None,
            selection: None,
            clip,
        });
    }
}

fn heatmap_color(value: f32) -> [f32; 4] {
    const STOPS: [[f32; 4]; 5] = [
        [0.04, 0.05, 0.10, 1.0],
        [0.10, 0.18, 0.45, 1.0],
        [0.55, 0.15, 0.55, 1.0],
        [0.95, 0.45, 0.15, 1.0],
        [1.00, 0.92, 0.55, 1.0],
    ];
    let level = (value.clamp(0.0, 1.0) * 24.0).round() / 24.0;
    let position = level * (STOPS.len() - 1) as f32;
    let index = position.floor() as usize;
    if index >= STOPS.len() - 1 {
        return STOPS[STOPS.len() - 1];
    }
    let fraction = position - index as f32;
    let mut color = [0.0_f32; 4];
    for channel in 0..4 {
        color[channel] =
            STOPS[index][channel] + (STOPS[index + 1][channel] - STOPS[index][channel]) * fraction;
    }
    color
}

fn graph_palette(index: usize) -> [f32; 4] {
    const PALETTE: [[f32; 4]; 4] = [
        [0.50, 0.90, 0.60, 1.0],
        [0.40, 0.80, 1.00, 1.0],
        [0.45, 0.60, 1.00, 1.0],
        [1.00, 0.80, 0.40, 1.0],
    ];

    PALETTE[index % PALETTE.len()]
}

/// Paints the dock-lock toggle in a floating window's title bar.
///
/// The chip paints the title-bar surface behind the glyph so a long title never
/// runs underneath the toggle. The padlock is accent-coloured when the window
/// is locked and muted otherwise.
fn paint_close_button(
    draw: &mut UiDrawList,
    entity: Entity,
    rect: UiRect,
    style: &UiResolvedTextStyle,
    theme: Option<&UiThemes>,
    clip: Option<UiRect>,
    hovered: bool,
) {
    if hovered {
        draw.commands.push(UiDrawCommand::Rect {
            entity,
            rect,
            color: with_alpha(token_color(theme, "accent", [0.30, 0.68, 0.96, 1.0]), 0.22),
            radius: [4.0; 4],
            clip,
        });
    }
    let size = 18.0;
    let glyph_width = size * 0.62;
    let mut close_style = style.clone();
    close_style.size = size;
    close_style.wrap = UiTextWrap::NoWrap;
    close_style.color = token_color(
        theme,
        if hovered { "text" } else { "text_muted" },
        [0.70, 0.74, 0.82, 1.0],
    );
    draw.commands.push(UiDrawCommand::Text {
        entity,
        rect: UiRect::new(
            rect.x + (rect.width - glyph_width) * 0.5,
            rect.y - 2.0,
            glyph_width,
            rect.height,
        ),
        text: "×".to_string(),
        style: close_style,
        caret: None,
        selection: None,
        clip,
    });
}

fn paint_dock_lock(
    draw: &mut UiDrawList,
    entity: Entity,
    window: UiRect,
    theme: Option<&UiThemes>,
    clip: Option<UiRect>,
    locked: bool,
    hovered: bool,
) {
    let chip = crate::dock::dock_lock_rect(window);
    let surface = token_color(theme, "surface", [0.085, 0.10, 0.14, 1.0]);
    let accent = token_color(theme, "accent", [0.26, 0.62, 0.92, 1.0]);
    let border = token_color(theme, "border", [0.22, 0.25, 0.33, 1.0]);
    let glyph = if locked || hovered {
        accent
    } else {
        token_color(theme, "text_muted", [0.60, 0.64, 0.74, 1.0])
    };
    let center_x = chip.x + chip.width * 0.5;
    let center_y = chip.y + chip.height * 0.5;

    draw.commands.push(UiDrawCommand::Rect {
        entity,
        rect: chip,
        color: if hovered {
            token_color(theme, "surface_alt", [0.11, 0.13, 0.18, 1.0])
        } else {
            surface
        },
        radius: [4.0; 4],
        clip,
    });
    draw.commands.push(UiDrawCommand::Border {
        entity,
        rect: chip,
        width: 1.0,
        color: if locked || hovered { accent } else { border },
        radius: [4.0; 4],
        clip,
    });
    // Shackle, then body over its lower half, then the keyhole.
    draw.commands.push(UiDrawCommand::Border {
        entity,
        rect: UiRect::new(center_x - 4.0, center_y - 6.5, 8.0, 8.0),
        width: 1.5,
        color: glyph,
        radius: [4.0; 4],
        clip,
    });
    draw.commands.push(UiDrawCommand::Rect {
        entity,
        rect: UiRect::new(center_x - 5.0, center_y - 2.0, 10.0, 7.0),
        color: glyph,
        radius: [1.5; 4],
        clip,
    });
    draw.commands.push(UiDrawCommand::Rect {
        entity,
        rect: UiRect::new(center_x - 1.0, center_y + 0.5, 2.0, 3.0),
        color: surface,
        radius: [1.0; 4],
        clip,
    });
}

fn token_color(theme: Option<&UiThemes>, name: &str, fallback: [f32; 4]) -> [f32; 4] {
    theme
        .and_then(|themes| themes.active.color(name))
        .unwrap_or(fallback)
}

fn with_alpha(mut color: [f32; 4], alpha: f32) -> [f32; 4] {
    color[3] *= alpha;
    color
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::UiPoint;

    fn window() -> UiRect {
        UiRect::new(100.0, 100.0, 300.0, 200.0)
    }

    #[test]
    fn resize_handles_cover_edges_and_corners() {
        let rect = window();
        for (point, expected) in [
            (UiPoint::new(102.0, 200.0), UiResizeHandle::Left),
            (UiPoint::new(398.0, 200.0), UiResizeHandle::Right),
            (UiPoint::new(250.0, 102.0), UiResizeHandle::Top),
            (UiPoint::new(250.0, 298.0), UiResizeHandle::Bottom),
            (UiPoint::new(102.0, 102.0), UiResizeHandle::TopLeft),
            (UiPoint::new(398.0, 102.0), UiResizeHandle::TopRight),
            (UiPoint::new(102.0, 298.0), UiResizeHandle::BottomLeft),
            (UiPoint::new(398.0, 298.0), UiResizeHandle::BottomRight),
        ] {
            assert_eq!(
                resize_handle_at(rect, point),
                Some(expected),
                "at {point:?}"
            );
        }
        assert_eq!(resize_handle_at(rect, UiPoint::new(250.0, 200.0)), None);
        assert_eq!(resize_handle_at(rect, UiPoint::new(50.0, 200.0)), None);
    }

    #[test]
    fn resized_rect_anchors_the_opposite_edge() {
        let origin = (100.0, 100.0);
        let size = (300.0, 200.0);
        for (handle, delta, expected) in [
            (
                UiResizeHandle::Right,
                (40.0, 0.0),
                (100.0, 100.0, 340.0, 200.0),
            ),
            (
                UiResizeHandle::Left,
                (40.0, 0.0),
                (140.0, 100.0, 260.0, 200.0),
            ),
            (
                UiResizeHandle::Bottom,
                (0.0, 10.0),
                (100.0, 100.0, 300.0, 210.0),
            ),
            (
                UiResizeHandle::Top,
                (0.0, -10.0),
                (100.0, 90.0, 300.0, 210.0),
            ),
            (
                UiResizeHandle::TopLeft,
                (-20.0, -10.0),
                (80.0, 90.0, 320.0, 210.0),
            ),
            (
                UiResizeHandle::TopRight,
                (20.0, -10.0),
                (100.0, 90.0, 320.0, 210.0),
            ),
            (
                UiResizeHandle::BottomLeft,
                (-20.0, 10.0),
                (80.0, 100.0, 320.0, 210.0),
            ),
            (
                UiResizeHandle::BottomRight,
                (20.0, 10.0),
                (100.0, 100.0, 320.0, 210.0),
            ),
        ] {
            assert_eq!(
                resized_rect(handle, origin, size, delta),
                expected,
                "handle {handle:?}"
            );
        }
    }

    #[test]
    fn resized_rect_clamps_the_moved_edge_to_the_minimum() {
        assert_eq!(
            resized_rect(
                UiResizeHandle::Left,
                (100.0, 100.0),
                (300.0, 200.0),
                (500.0, 0.0)
            ),
            (160.0, 100.0, 240.0, 200.0)
        );
        assert_eq!(
            resized_rect(
                UiResizeHandle::Top,
                (100.0, 100.0),
                (300.0, 200.0),
                (0.0, 500.0)
            ),
            (100.0, 140.0, 300.0, 160.0)
        );
    }

    #[test]
    fn resize_handle_cursors_follow_the_direction() {
        use crate::style::UiCursorIcon;
        for (handle, expected) in [
            (UiResizeHandle::Left, UiCursorIcon::ResizeWest),
            (UiResizeHandle::Right, UiCursorIcon::ResizeEast),
            (UiResizeHandle::Top, UiCursorIcon::ResizeNorth),
            (UiResizeHandle::Bottom, UiCursorIcon::ResizeSouth),
            (UiResizeHandle::TopLeft, UiCursorIcon::ResizeNwSe),
            (UiResizeHandle::BottomRight, UiCursorIcon::ResizeNwSe),
            (UiResizeHandle::TopRight, UiCursorIcon::ResizeNeSw),
            (UiResizeHandle::BottomLeft, UiCursorIcon::ResizeNeSw),
        ] {
            assert_eq!(handle.cursor(), expected, "handle {handle:?}");
        }
    }
}
