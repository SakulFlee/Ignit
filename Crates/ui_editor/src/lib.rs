//! WYSIWYG UI document editor built on the shared editor shell.
//!
//! The editor edits versioned Ignit UI documents (`.ui.ron`, `.ui.json`,
//! `.ui.toml`, or `.ui.yaml`) while rendering its own chrome with the same UI
//! stack as the projects it authors.
//!
//! # Editor document model
//!
//! [`UiEditorDocument`] implements [`ignit_editor::EditorDocument`] for
//! [`ignit_ui::UiDocument`]. It exposes the tree as an outliner, maps a
//! selected node to flat property descriptors for the inspector, applies
//! edits (layout, style, text, action, image, and widget properties) with
//! per-change diagnostics, and snapshots the whole document for undo/redo.
//! Documents are read and written through
//! [`ignit_serialization::DocumentFormat`], so the file extension selects the
//! serialization format while RON remains canonical.
//!
//! # Module, chrome, and panels
//!
//! [`UiEditorModule`] wires the editor into an Ignit [`ignit_app::App`]. On
//! setup it opens the configured document (or a built-in starter screen),
//! registers the editor with the shared [`ignit_editor::EditorShell`], installs
//! themes and a camera, and spawns the static chrome described by
//! [`UiEditorPanels`]: the top bar and status line, the outliner and themes
//! panels on the left, the inspector on the right, the diagnostics panel under
//! the canvas, and the selection outline and open-document dialog overlays.
//! The `ignit-ui-editor` [`ignit_app::UiSystem`] drives shortcuts, toolbar and
//! panel events, inspector edits, theme changes, hot reload, and canvas
//! panning, zooming, selection, moving, and resizing.
//!
//! The chrome is assembled from reusable [`ignit_ui::UiDocumentNode`] builders
//! exported by the [`chrome`] module and [`build_editor_chrome`]. Those builders
//! are pure functions and work without an ECS world or GPU device, which lets
//! hosts extend or test the chrome before spawning it. [`color_picker`] provides
//! the shared swatch field and floating HSV-wheel panel (RGB/HSV/HSL/HEX
//! modes, channel sliders and numeric fields, alpha, and hex) used by all
//! editor crates for `PropertyKind::Color` values. [`UiEditorSettings`] and
//! [`EditorUiState`] hold the module configuration and per-frame state.
//!
//! # Preview materialization
//!
//! In edit mode the module materializes the active document as a live preview
//! by calling [`ignit_ui::spawn_document`] with the root name
//! `"editor_preview"` whenever the document's state revision changes. The
//! spawned roots are tracked in [`EditorUiState::preview_roots`]; their
//! [`ignit_ui::UiView`] is fitted to the editor canvas by [`canvas::preview_view`]
//! with the display's window scale factor applied, so the preview stays
//! physically consistent at HiDPI scales. Canvas pointer input is resolved
//! against the same computed rectangles
//! through [`canvas::hit_test_document`] and [`canvas::start_drag`]. Entering
//! play mode hides the editor chrome and stretches the preview to the window.
//! The preview uses the normal UI document path, so the editor and the game
//! interpret layout, styling, and widgets identically.
//!
//! # Docking and the viewport
//!
//! [`default_dock_layout`] and [`install_dock_state`] enable an
//! [`ignit_ui::UiDockState`] with the `editor_root` host, a top inset for the
//! top bar, a floating scene viewport, and docked outliner, themes, inspector,
//! and diagnostics panels. The UI phase then publishes the reserved viewport
//! rectangle as [`ignit_ui::UiViewportRect`]. The editor treats that rectangle
//! as its canvas: preview views are positioned inside it, canvas hit testing is
//! clipped to it, and the floating viewport's scene body stays hidden so the
//! preview paints over the viewport window. When the viewport is closed or
//! invalid the preview roots are hidden, and toolbar input can toggle the
//! viewport through the dock state. [`viewport_for`] computes the same
//! rectangle for hosts that do not run the UI phase.

pub mod canvas;
pub mod color_picker;
mod document;
mod module;
mod ui;

pub use canvas::CanvasDrag;
pub use document::UiEditorDocument;
pub use module::{EditorUiState, UiEditorModule, UiEditorSettings};
pub use ui::UiEditorPanels;

/// Shared chrome builders used by document-specific editor panels.
pub mod chrome {
    pub use crate::ui::{
        button, checkbox, dropdown, expandable_outliner_row, format_hex, format_number,
        integer_field, list_row, number_field, outliner_row, panel, parse_hex, parse_property,
        property_row, section, text_field, widget_safe,
    };
}

/// Builds the editor chrome without an ECS world or GPU device.
///
/// Useful for editor applications that want to add panels before spawning.
///
/// # Examples
///
/// ```
/// let root = ignit_ui_editor::build_editor_chrome(1440.0, 900.0);
/// assert_eq!(root.id.as_str(), "editor_root");
/// assert!(root.children.iter().any(|child| child.id.as_str() == "editor_inspector"));
/// ```
pub fn build_editor_chrome(view_width: f32, view_height: f32) -> ignit_ui::UiDocumentNode {
    ui::build_editor_root(view_width, view_height)
}

pub use ignit_editor;

use ignit_ui::{
    UiDockAxis, UiDockLayout, UiDockNode, UiDockSide, UiDockState, UiLayout, UiStyle, UiTextStyle,
    UiViewportRect,
};

/// Default editor dock layout: outliner/themes on the left, inspector on the
/// right, diagnostics under the viewport.
///
/// # Examples
///
/// ```
/// let layout = ignit_ui_editor::default_dock_layout();
/// let rect = layout
///     .viewport_rect(ignit_ui::UiRect::new(0.0, 0.0, 1600.0, 900.0))
///     .expect("layout reserves a viewport");
/// assert!(rect.width > 0.0 && rect.width < 1600.0);
/// ```
pub fn default_dock_layout() -> UiDockLayout {
    UiDockLayout::new(UiDockNode::split_with(
        UiDockAxis::Horizontal,
        0.22,
        UiDockNode::tabs(["editor_outliner", "editor_themes"]),
        UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.76,
            UiDockNode::split_with(
                UiDockAxis::Vertical,
                0.72,
                UiDockNode::viewport(),
                UiDockNode::tabs(["editor_diagnostics"]),
            ),
            UiDockNode::tabs(["editor_inspector"]),
        ),
    ))
}

/// Installs the default editor layout and persistence path.
///
/// Enables docking on `state`, switches to the floating scene viewport, sets
/// the `editor_root` host and a `44.0` logical-pixel top inset for the editor
/// top bar, installs [`default_dock_layout`], and records `persist_path`.
///
/// # Examples
///
/// ```
/// use ignit_ui_editor::install_dock_state;
/// use ignit_ui::UiDockState;
///
/// let mut state = UiDockState::default();
/// install_dock_state(&mut state, Some("editor_layout.ron".to_string()));
/// assert!(state.enabled);
/// assert!(state.floating_viewport);
/// assert_eq!(state.host.as_ref().map(|id| id.as_str()), Some("editor_root"));
/// assert_eq!(state.top_inset, 44.0);
/// ```
pub fn install_dock_state(state: &mut UiDockState, persist_path: Option<String>) {
    state.enabled = true;
    state.floating_viewport = true;
    state.layout = default_dock_layout();
    state.host = Some("editor_root".into());
    state.top_inset = 44.0;
    state.persist_path = persist_path;
}

/// Shared panel style for the editor chrome.
pub fn panel_style() -> UiStyle {
    UiStyle::default()
        .class("panel")
        .radius(8.0)
        .padding_text(UiTextStyle {
            size: 14.0,
            ..Default::default()
        })
}

/// Convenience for preview roots: fill the preview size.
pub fn preview_layout(width: f32, height: f32) -> UiLayout {
    UiLayout::column().size(width, height)
}

/// The logical viewport reserved by the current dock layout, for hosts that do
/// not run the UI phase.
///
/// # Examples
///
/// ```
/// use ignit_ui_editor::{default_dock_layout, viewport_for};
///
/// let layout = default_dock_layout();
/// let viewport = viewport_for(&layout, 1600.0, 900.0);
/// assert!(viewport.valid);
/// assert!(viewport.width > 0.0 && viewport.height > 0.0);
/// ```
pub fn viewport_for(layout: &UiDockLayout, width: f32, height: f32) -> UiViewportRect {
    layout
        .viewport_rect(ignit_ui::UiRect::new(0.0, 0.0, width, height))
        .map(UiViewportRect::from_rect)
        .unwrap_or_default()
}

/// Re-exported for editor apps that build dock layouts by hand.
pub const CENTER: UiDockSide = UiDockSide::Center;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_has_a_central_viewport() {
        let layout = default_dock_layout();
        let viewport = layout
            .viewport_rect(ignit_ui::UiRect::new(0.0, 0.0, 1600.0, 900.0))
            .expect("viewport");
        assert!(viewport.width > 0.0);
        assert!(viewport.height > 0.0);
        assert!(viewport.width < 1600.0);
    }
}
