//! Unified editor application: one process and one shell for UI and scene
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/editor/architecture.html>
//!
//! documents.
//!
//! The document-specific crates keep their own standalone editor modules. This
//! crate composes their documents into a single chrome with shared outliner,
//! inspector, and diagnostics panels, and switches the centre viewport between
//! the UI canvas and the 3D scene.
//!
//! Add [`EditorAppModule`] with [`EditorAppSettings`] to an application. The
//! module opens a scene document (`ignit_scene_editor::SceneEditorDocument`) and
//! a UI document (`ignit_ui_editor::UiEditorDocument`) in one
//! `ignit_editor::EditorShell`, builds a shared top bar with a menu bar and
//! document tabs, and keeps their undo/redo stacks scoped per document.
//!
//! # Shell structure
//!
//! - The top bar hosts the File/Edit/Scene/View/Help menu, document tabs, the
//!   active document's title and dirty marker, undo/redo labels, and status.
//! - The shared outliner lists the active document's items; the shared
//!   inspector edits the selected item's properties, repopulating rows whenever
//!   the selection or property schema changes.
//! - Diagnostics are shown through the shared shell.
//! - The centre view follows the active document kind: UI documents show the
//!   interactive UI preview canvas, while scene documents show the reusable
//!   [`ignit_scene_editor::SceneViewport`] with orbit and free-flight cameras.
//! - Scene-panel **Add** / **Import Model** buttons open a floating Add /
//!   Import dialog for creating procedural shapes with editable settings or
//!   importing glTF models, with a shared PBR material override editor.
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

pub mod module;

pub use module::{EditorAppModule, EditorAppSettings, EditorAppState};
