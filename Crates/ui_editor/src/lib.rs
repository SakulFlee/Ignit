//! WYSIWYG UI document editor built on the shared editor shell.
//!
//! [`UiEditorDocument`] implements [`ignit_editor::EditorDocument`] for the
//! versioned `.ui.ron`, `.ui.json`, `.ui.toml`, or `.ui.yaml` model. The module
//! in [`crate::module`] renders the editor chrome with Ignit UI itself and
//! materializes the preview through the same [`ignit_ui::spawn_document`] path
//! the game uses.

pub mod canvas;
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
        button, checkbox, dropdown, format_hex, format_number, list_row, outliner_row, panel,
        parse_hex, parse_property, property_row, section, text_field, widget_safe,
    };
}

/// Builds the editor chrome without an ECS world or GPU device.
///
/// Useful for editor applications that want to add panels before spawning.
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
