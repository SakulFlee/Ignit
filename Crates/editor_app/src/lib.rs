//! Unified editor application: one process and one shell for UI and scene
//! documents.
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/editor/architecture.html>
//!
//! The document-specific crates keep their own standalone editor modules. This
//! crate composes their documents into a single chrome with shared outliner,
//! inspector, and diagnostics panels, and switches the centre viewport between
//! the UI canvas, the 3D scene, and the 2D scene. Files load through the unified
//! versioned `SceneDocument` envelope (3D, 2D, or UI) with legacy fallbacks;
//! 3D and 2D scenes can also reference nested UI scene layers.
//!
//! Add [`EditorAppModule`] with [`EditorAppSettings`] to an application. The
//! module opens at most one startup document (selected by [`EditorDocumentMode`]
//! from its extension) in one `ignit_editor::EditorShell`. Additional scene and
//! UI documents open from Project Explorer into centre-viewport tabs, reusing
//! an existing tab for the same path and parsing the target before changing
//! the shell. Undo/redo and view state (scene camera orbit/free-flight, UI
//! preview zoom/pan, outliner expansion, and selection) are scoped per
//! document.
//!
//! [`EditorLauncherModule`] is the standalone desktop start screen. Its UI is
//! an authored RON document spawned through `ignit_ui::spawn_document`; it
//! lists pinned/searchable recent projects, opens a project in editor mode,
//! adds existing projects from custom paths, and creates projects through
//! `ignit init`. Setting `IGNIT_EDITOR=1` starts [`EditorAppModule`] visible
//! even when its settings start hidden.
//!
//! # Shell structure
//!
//! - Document tabs live inside the centre viewport and act as the document
//!   switcher; each tab shows its title, dirty marker, and close button. Only
//!   the active tab's preview is realized; activating another tab tears down
//!   the previous preview and resynchronizes the new document's view state.
//! - Editor-wide chrome lives in a dedicated top bar across the top of the
//!   editor. The File/Edit/Scene/View/Help menus sit on the left and the status
//!   line sits on the right beneath a reserved top inset; Exit lives in the File
//!   menu. Scene documents keep Save and Close in the Scene window, while
//!   Project Explorer keeps its own header controls only. Mode-specific chrome
//!   follows the active tab: scene tabs show the viewport transform toolbars
//!   and Object Settings overlay, while UI tabs show the interactive preview
//!   canvas and docked Inspector.
//! - Closing a dirty tab, File → Close Active, or an application exit request
//!   (close button, `EngineEvent::RequestClose`, or window close interception)
//!   opens a modal Save/Discard/Cancel dialog. Multi-document exits use one
//!   aggregate Save All / Discard All / Cancel prompt; cancel or `Esc`
//!   preserves state and failed saves keep the dialog open.
//! - The shared outliner lists the active document's items and filters them
//!   through the Scene window search field. UI documents edit the selected
//!   item's properties in the docked Inspector column; scene documents use a
//!   persistent bottom-left **Object Settings** overlay in the active viewport,
//!   with grouped inline Position/Rotation/Scale rows, Euler XYZ rotation
//!   degrees, and swatch-driven RGBA color picking.
//! - Diagnostics are shown through the shared shell.
//! - Scene-panel **Add** and **Import Model** buttons open separate permanently
//!   floating, non-dockable dialogs raised above other windows. **Add Shape**
//!   creates a procedural primitive and selects it for Object Settings;
//!   **Import Model** picks a glTF asset and edits a shared PBR material
//!   override.
//! - The bottom-docked **Project Explorer** browses the recursive runtime
//!   `Assets/` catalog through a cached
//!   [`project_explorer::ProjectAssetIndex`] backed by
//!   [`ignit_file_manager::AssetCatalog`], with a folder tree and wrapping
//!   asset-card grid (texture previews included), search, classification,
//!   Refresh, double-click/Open for scene and UI documents, click-to-play/stop
//!   audio previews on the UI bus with a compact waveform strip on the active
//!   card and detailed waveform/spectrogram visualization in the Audio panel,
//!   drag-and-drop of glTF models (to the viewport), textures (to material
//!   channels or previews), and UI scenes onto a 3D/2D scene viewport to add
//!   resolved layers. Logical paths stay separate from storage URLs, `Browse…`
//!   buttons open the explorer as a picker while quick dropdowns remain
//!   available, and the layout engine reserves window title chrome globally so
//!   docked and floating panels never clip into headers.
//! - When `manage_debug_ui` is enabled and debug panels are present, their
//!   windows are adopted into the editor's dock and shown/hidden with it.
//! - `EditorAppSettings::toggle_key` turns the editor into a toggleable in-game
//!   overlay; `start_visible = false` starts it hidden with a mobile toggle
//!   button available for touch devices.
//!
//! # Example
//!
//! ```no_run
//! use ignit_app::App;
//! use ignit_editor_app::{EditorAppModule, EditorAppSettings};
//!
//! let settings = EditorAppSettings {
//!     title: "My Project Editor".to_string(),
//!     ..Default::default()
//! };
//! let app = App::new().add_module(EditorAppModule::new(settings));
//! # drop(app);
//! ```

pub(crate) fn ensure_rustls_provider() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        #[allow(deprecated)] // ring is the non-aws-lc provider; rustls notes it lacks PQ support.
        let provider = rustls::crypto::ring::default_provider();
        let _ = provider.install_default();
    });
}

pub mod audio_preview;
pub mod launcher;
pub mod module;
mod physics_preview;
pub mod project_explorer;

pub use launcher::{
    EDITOR_MODE_ENV, EDITOR_OPEN_ENV, EditorLauncherModule, EditorLauncherSettings, LAUNCHER_UI_RON,
};
pub use module::{
    EditorAppModule, EditorAppSettings, EditorAppState, EditorDocumentMode, editor_mode_requested,
};
