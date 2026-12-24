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
//!   active document's title and dirty marker, undo/redo labels, status, and a
//!   top-right close button that requests application exit while the editor is
//!   visible (including fullscreen mode).
//! - The shared outliner lists the active document's items and filters them
//!   through the Scene window search field. UI documents edit the selected
//!   item's properties in the docked Inspector column; scene documents use a
//!   persistent bottom-left **Object Settings** overlay in the active viewport,
//!   with grouped inline Position/Rotation/Scale rows, Euler XYZ rotation
//!   degrees, and swatch-driven RGBA color picking.
//! - Diagnostics are shown through the shared shell.
//! - The centre view follows the active document kind: UI documents show the
//!   interactive UI preview canvas, while scene documents show the reusable
//!   [`ignit_scene_editor::SceneViewport`] with orbit and free-flight cameras
//!   and always-on light, trigger-volume, and audio source markers.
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
//!   Refresh, click-to-play/stop audio previews on the UI bus with a compact
//!   waveform strip on the active card and detailed waveform/spectrogram
//!   visualization in the Audio panel, and drag-and-drop of glTF models (to the
//!   viewport) and textures (to material channels or previews). Logical paths
//!   stay separate from
//!   storage URLs, `Browse…` buttons open the explorer as a picker while quick
//!   dropdowns remain available, and the layout engine reserves window title
//!   chrome globally so docked and floating panels never clip into headers.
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

pub mod audio_preview;
pub mod module;
pub mod project_explorer;

pub use module::{EditorAppModule, EditorAppSettings, EditorAppState};
