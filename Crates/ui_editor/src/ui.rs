//! Static editor chrome builders and panel IDs.

use ignit_editor::{PropertyKind, PropertyValue};
use ignit_ui::{
    UiDimension, UiDocumentNode, UiEdges, UiLayout, UiLengthPercentage, UiStyle, UiTextStyle,
    UiWidgetSpec,
};

/// ID of the editor chrome root node.
pub const ROOT: &str = "editor_root";
/// ID of the editor toolbar/status strip.
pub const TOPBAR: &str = "editor_topbar";
/// ID of the dockable outliner panel window.
pub const OUTLINER: &str = "editor_outliner";
/// ID of the dockable themes panel window.
pub const THEMES: &str = "editor_themes";
/// ID of the dockable inspector panel window.
pub const INSPECTOR: &str = "editor_inspector";
/// ID of the dockable diagnostics panel window.
pub const DIAGNOSTICS: &str = "editor_diagnostics";
/// ID of the outliner panel body.
pub const OUTLINER_BODY: &str = "editor_outliner_body";
/// ID of the inspector panel body.
pub const INSPECTOR_BODY: &str = "editor_inspector_body";
/// ID of the themes panel body.
pub const THEMES_BODY: &str = "editor_themes_body";
/// ID of the diagnostics panel body.
pub const DIAGNOSTICS_BODY: &str = "editor_diagnostics_body";
/// ID of the list container rebuilt with outliner rows.
pub const OUTLINER_LIST: &str = "editor_outliner_list";
/// ID of the list container rebuilt with inspector property rows.
pub const INSPECTOR_LIST: &str = "editor_inspector_list";
/// ID of the list container rebuilt with theme controls.
pub const THEMES_LIST: &str = "editor_themes_list";
/// ID of the list container rebuilt with diagnostics entries.
pub const DIAGNOSTICS_LIST: &str = "editor_diagnostics_list";
/// ID of the overlay rectangle drawn around the selected preview node.
pub const SELECTION_OUTLINE: &str = "editor_selection_outline";
/// ID of the status label in the toolbar.
pub const STATUS: &str = "editor_status";
/// ID of the modal open-document dialog.
pub const OPEN_DIALOG: &str = "editor_open_dialog";
/// ID of the path text box in the open-document dialog.
pub const OPEN_PATH_INPUT: &str = "editor_open_path";
/// ID of the candidate list in the open-document dialog.
pub const OPEN_LIST: &str = "editor_open_list";
/// ID of the theme file path text box.
pub const THEME_PATH_INPUT: &str = "editor_theme_path";
/// Prefix for the shared color-picker floating panel in this editor.
pub const COLOR_PICKER_PREFIX: &str = "editor_color_picker";

/// Label + value row used by the inspector and theme editor.
pub fn property_row(
    id: impl Into<String>,
    label: impl Into<String>,
    input: UiDocumentNode,
) -> UiDocumentNode {
    let id: String = id.into();
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .width_full()
                .height(34.0)
                .gap(8.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new(format!("{}_label", label_to_id(&input.id)))
                .text(label)
                .layout(UiLayout::default().width(104.0).shrink(0.0))
                .style(
                    UiStyle::default()
                        .padding_text(UiTextStyle {
                            size: 12.0,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            ellipsis: true,
                            color: ignit_ui::UiColor::token("text_muted"),
                            ..Default::default()
                        })
                        .class("muted"),
                ),
        )
        .child(input)
}

fn label_to_id(id: &ignit_ui::UiId) -> String {
    id.as_str()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// Builds a short uppercase-style section heading row for editor panels.
pub fn section(title: impl Into<String>, id: impl Into<String>) -> UiDocumentNode {
    let id: String = id.into();
    UiDocumentNode::new(id)
        .text(title)
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(4.0),
                    right: UiLengthPercentage::Length(4.0),
                    top: UiLengthPercentage::Length(8.0),
                    bottom: UiLengthPercentage::Length(0.0),
                })
                .shrink(0.0),
        )
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 13.0,
            weight: 600,
            color: ignit_ui::UiColor::token("text"),
            ..Default::default()
        }))
}

/// Builds a single-line focusable text box node.
///
/// `numeric` marks the box as numeric for on-screen keyboards, and `width` is
/// the logical width before layout shrinking.
///
/// # Examples
///
/// ```
/// use ignit_ui_editor::chrome::text_field;
///
/// let field = text_field("inspector_width", "320", true, 120.0);
/// assert_eq!(field.id.as_str(), "inspector_width");
/// ```
pub fn text_field(
    id: impl Into<String>,
    value: impl Into<String>,
    numeric: bool,
    width: f32,
) -> UiDocumentNode {
    let value = value.into();
    let id: String = id.into();
    let mut layout = UiLayout::default()
        .width(width)
        .height(28.0)
        .padding_edges(UiEdges {
            left: UiLengthPercentage::Length(8.0),
            right: UiLengthPercentage::Length(8.0),
            top: UiLengthPercentage::Zero,
            bottom: UiLengthPercentage::Zero,
        })
        .shrink(1.0);
    layout.min_width = UiDimension::Length(64.0);
    UiDocumentNode::new(id)
        .layout(layout)
        .text(value.clone())
        .widget(UiWidgetSpec::TextBox {
            value,
            placeholder: String::new(),
            multiline: false,
            numeric,
            drag_step: numeric.then_some(1.0),
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 13.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

/// Builds a numeric field with wheel and drag step metadata.
pub fn number_field(
    id: impl Into<String>,
    value: impl Into<String>,
    width: f32,
    step: f32,
    min: Option<f32>,
    max: Option<f32>,
) -> UiDocumentNode {
    let value = value.into();
    let id: String = id.into();
    let mut layout = UiLayout::default()
        .width(width)
        .height(28.0)
        .padding_edges(UiEdges {
            left: UiLengthPercentage::Length(8.0),
            right: UiLengthPercentage::Length(8.0),
            top: UiLengthPercentage::Zero,
            bottom: UiLengthPercentage::Length(0.0),
        })
        .shrink(1.0);
    layout.min_width = UiDimension::Length(64.0);
    UiDocumentNode::new(id)
        .layout(layout)
        .text(value.clone())
        .widget(UiWidgetSpec::TextBox {
            value,
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(step.max(1.0e-6)),
            drag_min: min,
            drag_max: max,
            drag_integer: false,
            read_only: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 13.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

/// Builds a numeric field that rounds wheel/drag input to integers.
pub fn integer_field(
    id: impl Into<String>,
    value: impl Into<String>,
    width: f32,
    min: Option<f32>,
    max: Option<f32>,
) -> UiDocumentNode {
    let value = value.into();
    let id: String = id.into();
    let mut layout = UiLayout::default()
        .width(width)
        .height(28.0)
        .padding_edges(UiEdges {
            left: UiLengthPercentage::Length(8.0),
            right: UiLengthPercentage::Length(8.0),
            top: UiLengthPercentage::Zero,
            bottom: UiLengthPercentage::Zero,
        })
        .shrink(1.0);
    layout.min_width = UiDimension::Length(64.0);
    UiDocumentNode::new(id)
        .layout(layout)
        .text(value.clone())
        .widget(UiWidgetSpec::TextBox {
            value,
            placeholder: String::new(),
            multiline: false,
            numeric: true,
            drag_step: Some(1.0),
            drag_min: min,
            drag_max: max,
            drag_integer: true,
            read_only: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 13.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

/// Builds a focusable checkbox node with the given initial state and width.
pub fn checkbox(id: impl Into<String>, value: bool, width: f32) -> UiDocumentNode {
    let id: String = id.into();
    UiDocumentNode::new(id)
        .layout(UiLayout::default().width(width).height(24.0).shrink(0.0))
        .widget(UiWidgetSpec::Checkbox { checked: value })
        .focusable()
        .style(UiStyle::default().class("panel"))
}

/// Builds a focusable closed dropdown node selecting `selected` by index.
pub fn dropdown(
    id: impl Into<String>,
    options: Vec<String>,
    selected: usize,
    width: f32,
) -> UiDocumentNode {
    let id: String = id.into();
    let mut layout = UiLayout::default().width(width).height(28.0).shrink(1.0);
    layout.min_width = UiDimension::Length(64.0);
    UiDocumentNode::new(id)
        .layout(layout)
        .widget(UiWidgetSpec::Dropdown {
            options,
            selected,
            open: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 13.0,
            ..Default::default()
        }))
}

/// Builds a focusable button node with a child label.
///
/// # Examples
///
/// ```
/// use ignit_ui_editor::chrome::button;
///
/// let button = button("toolbar_save", "Save");
/// assert_eq!(button.id.as_str(), "toolbar_save");
/// assert_eq!(button.children.len(), 1);
/// ```
pub fn button(id: impl Into<String>, label: impl Into<String>) -> UiDocumentNode {
    let id = id.into();
    let label = label.into();
    UiDocumentNode::new(id.clone())
        .layout(
            UiLayout::default()
                .height(28.0)
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(10.0),
                    right: UiLengthPercentage::Length(10.0),
                    top: UiLengthPercentage::Zero,
                    bottom: UiLengthPercentage::Zero,
                })
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(UiWidgetSpec::Button {
            label: label.clone(),
        })
        .focusable()
        .style(UiStyle::default().class("panel"))
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .text(label)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 13.0,
                    ..Default::default()
                })),
        )
}

/// Builds an absolutely positioned floating window panel wrapping `body`.
///
/// `body_id` is used to derive the frame child ID (`{body_id}_frame`). The
/// layout engine reserves the floating-window title bar automatically; the
/// frame adds a small inner gutter and scrolls vertically around `body`.
pub fn panel(
    id: &str,
    title: &str,
    body_id: &str,
    body: UiDocumentNode,
    width: f32,
    height: f32,
) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::default()
                .width(width)
                .height(height)
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(0.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(0.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(UiWidgetSpec::FloatingWindow {
            title: title.to_string(),
            open: true,
        })
        .style(UiStyle::default().class("panel"))
        .child(
            UiDocumentNode::new(format!("{body_id}_frame"))
                .layout(
                    UiLayout::column()
                        .width_full()
                        .height_full()
                        .padding_edges(UiEdges {
                            left: UiLengthPercentage::Length(8.0),
                            right: UiLengthPercentage::Length(8.0),
                            top: UiLengthPercentage::Length(4.0),
                            bottom: UiLengthPercentage::Length(8.0),
                        })
                        .gap(4.0),
                )
                .scroll()
                .child(body),
        )
}

/// Builds the whole editor shell UI.
pub fn build_editor_root(view_width: f32, view_height: f32) -> UiDocumentNode {
    let topbar = UiDocumentNode::new(TOPBAR)
        .layout(
            UiLayout::row()
                .width_full()
                .height(44.0)
                .padding(6.0)
                .gap(6.0)
                .align_items(ignit_ui::UiAlign::Center)
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(0.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(0.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .style(UiStyle::default().class("panel"))
        .child(button("toolbar_save", "Save"))
        .child(button("toolbar_open", "Open"))
        .child(button("toolbar_close", "Close"))
        .child(button("toolbar_viewport", "Viewport"))
        .child(button("toolbar_undo", "Undo"))
        .child(button("toolbar_redo", "Redo"))
        .child(button("toolbar_play", "Play"))
        .child(button("toolbar_device", "Desktop"))
        .child(button("toolbar_zoom_out", "−"))
        .child(button("toolbar_zoom_in", "+"))
        .child(button("toolbar_reset_view", "Center"))
        .child(
            UiDocumentNode::new(STATUS)
                .text("Ready")
                .layout(
                    UiLayout::row()
                        .grow()
                        .height(24.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    color: ignit_ui::UiColor::token("text_muted"),
                    ..Default::default()
                })),
        );

    let outliner_body = UiDocumentNode::new(OUTLINER_BODY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(
            UiDocumentNode::new("outliner_actions")
                .layout(UiLayout::column().width_full().gap(4.0).shrink(0.0))
                .child(
                    UiDocumentNode::new("outliner_actions_root")
                        .layout(UiLayout::row().width_full().height(30.0).gap(4.0))
                        .child(button("toolbar_add", "+ Child"))
                        .child(button("toolbar_add_sibling", "+ Sibling"))
                        .child(button("toolbar_delete", "Delete")),
                )
                .child(
                    UiDocumentNode::new("outliner_actions_tree")
                        .layout(UiLayout::row().width_full().height(30.0).gap(4.0))
                        .child(button("toolbar_up", "Up"))
                        .child(button("toolbar_down", "Down"))
                        .child(button("toolbar_reparent", "Out"))
                        .child(button("toolbar_duplicate", "Duplicate")),
                ),
        )
        .child(
            UiDocumentNode::new("outliner_hint")
                .text("Select a node. Children are indented.")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    color: ignit_ui::UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new(OUTLINER_LIST)
                .layout(UiLayout::column().width_full().gap(0.0).shrink(0.0)),
        );

    let themes_body = UiDocumentNode::new(THEMES_BODY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(section("Appearance", "themes_appearance_header"))
        .child(property_row(
            "themes_active_row",
            "Theme",
            dropdown(
                "theme_active",
                vec!["dark".into(), "light".into()],
                0,
                170.0,
            ),
        ))
        .child(property_row(
            "themes_path_row",
            "Theme file",
            text_field(THEME_PATH_INPUT, "editor_theme.ron", false, 190.0),
        ))
        .child(
            UiDocumentNode::new("themes_actions")
                .layout(UiLayout::row().width_full().height(32.0).gap(6.0))
                .child(button("toolbar_load_theme", "Load theme"))
                .child(button("toolbar_save_theme", "Save theme")),
        )
        .child(section("Colors", "themes_colors_header"))
        .child(
            UiDocumentNode::new(THEMES_LIST)
                .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
        );

    let inspector_body = UiDocumentNode::new(INSPECTOR_BODY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(
            UiDocumentNode::new("inspector_hint")
                .text("Select a node to edit its properties.")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    color: ignit_ui::UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new(INSPECTOR_LIST)
                .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
        );

    let diagnostics_body = UiDocumentNode::new(DIAGNOSTICS_BODY)
        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0))
        .child(
            UiDocumentNode::new(DIAGNOSTICS_LIST)
                .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
        );

    let outline = UiDocumentNode::new(SELECTION_OUTLINE)
        .layout(
            UiLayout::default()
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(0.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(0.0),
                    bottom: UiDimension::Auto,
                })
                .size(0.0, 0.0),
        )
        .style(UiStyle {
            visible: Some(false),
            border: Some(ignit_ui::UiBorder {
                width: 2.0,
                color: ignit_ui::UiColor::token("accent"),
            }),
            ..Default::default()
        });

    let open_dialog = UiDocumentNode::new(OPEN_DIALOG)
        .layout(
            UiLayout::column()
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(420.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(220.0),
                    bottom: UiDimension::Auto,
                })
                .size(600.0, 420.0)
                .padding(16.0)
                .gap(10.0),
        )
        .widget(UiWidgetSpec::Modal { open: false })
        .style(UiStyle::default().class("panel").visible(false))
        .child(
            UiDocumentNode::new("editor_open_title")
                .text("Open UI document")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 20.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(text_field(
            OPEN_PATH_INPUT,
            "Assets/Scenes/editor_demo.ui.ron",
            false,
            560.0,
        ))
        .child(
            UiDocumentNode::new(OPEN_LIST)
                .layout(
                    UiLayout::column()
                        .width_full()
                        .height(230.0)
                        .gap(0.0)
                        .shrink(0.0),
                )
                .scroll(),
        )
        .child(
            UiDocumentNode::new("editor_open_actions")
                .layout(UiLayout::row().width_full().height(32.0).gap(8.0))
                .child(button("open_confirm", "Open"))
                .child(button("open_cancel", "Cancel")),
        );

    let mut root = UiDocumentNode::new(ROOT)
        .layout(UiLayout::row().width_full().height_full())
        .style(UiStyle::default())
        .child(outline)
        .child(topbar)
        .child(panel(
            OUTLINER,
            "Outliner",
            OUTLINER_BODY,
            outliner_body,
            320.0,
            420.0,
        ))
        .child(panel(
            THEMES,
            "Themes",
            THEMES_BODY,
            themes_body,
            320.0,
            420.0,
        ))
        .child(panel(
            INSPECTOR,
            "Inspector",
            INSPECTOR_BODY,
            inspector_body,
            340.0,
            520.0,
        ))
        .child(panel(
            DIAGNOSTICS,
            "Diagnostics",
            DIAGNOSTICS_BODY,
            diagnostics_body,
            640.0,
            220.0,
        ))
        .child(open_dialog)
        .child(crate::color_picker::panel(
            COLOR_PICKER_PREFIX,
            [1.0, 1.0, 1.0, 1.0],
        ));
    root.view = Some(ignit_ui::UiView {
        size: ignit_ui::UiSize::new(view_width.max(1.0), view_height.max(1.0)),
        order: 10,
        ..Default::default()
    });
    root
}

/// Sanitizes a property ID for use in a widget ID.
pub fn widget_safe(id: &str) -> String {
    id.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// A text-only row for the diagnostics list.
pub fn list_row(id: impl Into<String>, value: impl Into<String>, selected: bool) -> UiDocumentNode {
    let id: String = id.into();
    let background = if selected {
        Some(ignit_ui::UiColor::token("surface_alt"))
    } else {
        None
    };
    let mut style = UiStyle::default().radius(4.0);
    style.background = background;
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .width_full()
                .height(24.0)
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(6.0),
                    right: UiLengthPercentage::Length(4.0),
                    top: UiLengthPercentage::Zero,
                    bottom: UiLengthPercentage::Zero,
                })
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .text(value)
        .focusable()
        .style(style.padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ellipsis: true,
            ..Default::default()
        }))
}

/// An outliner row with shape-drawn tree guides.
///
/// Guide lines are real nodes instead of box-drawing glyphs, so the tree works
/// with the bundled font on every platform. Rows are single-line and ellipsize
/// when the label does not fit.
#[allow(clippy::too_many_arguments)]
pub fn outliner_row(
    id: impl Into<String>,
    value: impl Into<String>,
    depth: usize,
    ancestors_last: &[bool],
    is_last: bool,
    has_children: bool,
    selected: bool,
) -> UiDocumentNode {
    outliner_row_impl(
        id.into(),
        value.into(),
        depth,
        ancestors_last,
        is_last,
        has_children,
        selected,
        None,
    )
}

/// An outliner row with a clickable disclosure arrow for expanding children.
///
/// Keeps the same tree guides and selection styling as [`outliner_row`] while
/// replacing the plain child marker with a `▾`/`▸` toggle. The toggle is a
/// separate focusable node so clicking it can expand or collapse the row
/// without changing selection.
#[allow(clippy::too_many_arguments)]
pub fn expandable_outliner_row(
    id: impl Into<String>,
    value: impl Into<String>,
    depth: usize,
    ancestors_last: &[bool],
    is_last: bool,
    has_children: bool,
    expanded: bool,
    selected: bool,
    toggle_id: impl Into<String>,
) -> UiDocumentNode {
    outliner_row_impl(
        id.into(),
        value.into(),
        depth,
        ancestors_last,
        is_last,
        has_children,
        selected,
        Some((
            toggle_id.into(),
            if expanded { "▾" } else { "▸" }.to_string(),
        )),
    )
}

#[allow(clippy::too_many_arguments)]
fn outliner_row_impl(
    id: String,
    value: String,
    depth: usize,
    ancestors_last: &[bool],
    is_last: bool,
    has_children: bool,
    selected: bool,
    toggle: Option<(String, String)>,
) -> UiDocumentNode {
    const STEP: f32 = 14.0;
    const HEIGHT: f32 = 24.0;
    const INSET: f32 = 6.0;
    let background = if selected {
        Some(ignit_ui::UiColor::token("surface_alt"))
    } else {
        None
    };
    let mut style = UiStyle::default().radius(4.0);
    style.background = background;
    let indent = INSET + depth as f32 * STEP + 4.0 + if toggle.is_some() { 14.0 } else { 0.0 };
    let label = UiDocumentNode::new(format!("{id}_label"))
        .layout(
            UiLayout::row()
                .width_full()
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(indent),
                    right: UiLengthPercentage::Length(4.0),
                    top: UiLengthPercentage::Zero,
                    bottom: UiLengthPercentage::Zero,
                })
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .text(value)
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ellipsis: true,
            ..Default::default()
        }));
    let mut row = UiDocumentNode::new(id.clone())
        .layout(
            UiLayout::row()
                .width_full()
                .height(HEIGHT)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .focusable()
        .style(style)
        .child(label);

    if depth > 0 {
        for (index, ancestor_last) in ancestors_last.iter().skip(1).enumerate() {
            if !*ancestor_last {
                row = row.child(guide(
                    format!("{id}_guide_{index}"),
                    INSET + index as f32 * STEP + STEP * 0.5,
                    0.0,
                    1.0,
                    HEIGHT,
                ));
            }
        }
        let connector_x = INSET + (depth - 1) as f32 * STEP + STEP * 0.5;
        let connector_height = if is_last { HEIGHT * 0.5 } else { HEIGHT };
        row = row
            .child(guide(
                format!("{id}_connector"),
                connector_x,
                0.0,
                1.0,
                connector_height,
            ))
            .child(guide(
                format!("{id}_branch"),
                connector_x,
                HEIGHT * 0.5 - 0.5,
                STEP * 0.5,
                1.0,
            ));
        if has_children && toggle.is_none() {
            row = row.child(guide(
                format!("{id}_node"),
                connector_x - 2.0,
                HEIGHT * 0.5 - 2.0,
                5.0,
                5.0,
            ));
        }
    } else if has_children && toggle.is_none() {
        row = row.child(guide(
            format!("{id}_node"),
            1.0,
            HEIGHT * 0.5 - 2.0,
            5.0,
            5.0,
        ));
    }

    if let Some((toggle_id, arrow)) = toggle {
        let arrow_node = UiDocumentNode::new(toggle_id.clone())
            .layout(
                UiLayout::row()
                    .absolute()
                    .inset(UiEdges {
                        left: UiDimension::Length(INSET + depth as f32 * STEP),
                        right: UiDimension::Auto,
                        top: UiDimension::Length(0.0),
                        bottom: UiDimension::Auto,
                    })
                    .size(16.0, HEIGHT)
                    .justify(ignit_ui::UiJustify::Center)
                    .align_items(ignit_ui::UiAlign::Center)
                    .shrink(0.0),
            )
            .focusable()
            .style(UiStyle::default())
            .child(
                UiDocumentNode::new(format!("{toggle_id}_label"))
                    .text(arrow)
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 11.0,
                        wrap: ignit_ui::UiTextWrap::NoWrap,
                        color: ignit_ui::UiColor::token("text_muted"),
                        ..Default::default()
                    })),
            );
        row = row.child(arrow_node);
    }
    row
}

fn guide(id: impl Into<String>, x: f32, y: f32, width: f32, height: f32) -> UiDocumentNode {
    let id: String = id.into();
    UiDocumentNode::new(id)
        .layout(
            UiLayout::default()
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(x),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(y),
                    bottom: UiDimension::Auto,
                })
                .size(width, height),
        )
        .style(UiStyle::default().background(ignit_ui::UiColor::token("text_muted")))
}

/// Editor panels advertised to the shell.
pub struct UiEditorPanels;
impl UiEditorPanels {
    /// Returns the panel descriptors registered with the shared editor shell.
    ///
    /// The outliner and themes occupy the left region, the inspector the right
    /// region, and diagnostics the bottom region.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui_editor::UiEditorPanels;
    ///
    /// let panels = UiEditorPanels::descriptors();
    /// assert_eq!(panels.len(), 4);
    /// ```
    pub fn descriptors() -> Vec<ignit_editor::PanelDescriptor> {
        use ignit_editor::{PanelDescriptor, PanelRegion};
        vec![
            PanelDescriptor::new(OUTLINER, "Outliner", PanelRegion::Left).order(10),
            PanelDescriptor::new(THEMES, "Themes", PanelRegion::Left).order(20),
            PanelDescriptor::new(INSPECTOR, "Inspector", PanelRegion::Right).order(10),
            PanelDescriptor::new(DIAGNOSTICS, "Diagnostics", PanelRegion::Bottom).order(10),
        ]
    }
}

/// Parses a raw inspector string using the property kind's expected format.
pub fn parse_property(kind: &PropertyKind, raw: &str) -> Result<PropertyValue, String> {
    match kind {
        PropertyKind::Text => Ok(PropertyValue::Text(raw.to_string())),
        PropertyKind::Bool => Ok(PropertyValue::Bool(raw.eq_ignore_ascii_case("true"))),
        PropertyKind::Number { .. } => raw
            .trim()
            .parse::<f64>()
            .map(PropertyValue::Number)
            .map_err(|error| error.to_string()),
        PropertyKind::Integer { .. } => raw
            .trim()
            .parse::<i64>()
            .map(PropertyValue::Integer)
            .map_err(|error| error.to_string()),
        PropertyKind::Color => parse_hex(raw)
            .map(PropertyValue::Color)
            .ok_or_else(|| format!("invalid colour '{raw}'")),
        PropertyKind::Choice { options } => {
            if let Ok(index) = raw.parse::<usize>()
                && let Some(option) = options.get(index)
            {
                return Ok(PropertyValue::Choice(option.clone()));
            }
            Ok(PropertyValue::Choice(raw.to_string()))
        }
        PropertyKind::Vector2 => {
            let values: Vec<f32> = raw
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() != 2 {
                return Err("expected x, y".to_string());
            }
            Ok(PropertyValue::Vector2([values[0], values[1]]))
        }
    }
}

/// Formats a number for an inspector text field.
pub fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1.0e-4 {
        format!("{value:.0}")
    } else {
        format!("{value:.3}")
    }
}

/// Formats an RGBA colour as `#RRGGBBAA`.
pub fn format_hex(color: [f32; 4]) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        channel(color[0]),
        channel(color[1]),
        channel(color[2]),
        channel(color[3])
    )
}

/// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA`.
pub fn parse_hex(raw: &str) -> Option<[f32; 4]> {
    let raw = raw.trim().trim_start_matches('#');
    let (r, g, b, a) = match raw.len() {
        3 => (
            u8::from_str_radix(&raw[0..1], 16).ok()? * 17,
            u8::from_str_radix(&raw[1..2], 16).ok()? * 17,
            u8::from_str_radix(&raw[2..3], 16).ok()? * 17,
            255,
        ),
        6 => (
            u8::from_str_radix(&raw[0..2], 16).ok()?,
            u8::from_str_radix(&raw[2..4], 16).ok()?,
            u8::from_str_radix(&raw[4..6], 16).ok()?,
            255,
        ),
        8 => (
            u8::from_str_radix(&raw[0..2], 16).ok()?,
            u8::from_str_radix(&raw[2..4], 16).ok()?,
            u8::from_str_radix(&raw[4..6], 16).ok()?,
            u8::from_str_radix(&raw[6..8], 16).ok()?,
        ),
        _ => return None,
    };
    Some([
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ])
}
