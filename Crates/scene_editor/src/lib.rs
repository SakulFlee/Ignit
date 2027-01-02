//! Scene editor for Ignit procedural scene documents.
//!
//! The crate contains three layers that can be used together or independently:
//!
//! - [`SceneEditorDocument`] implements `ignit_editor::EditorDocument` for a
//!   `SceneBuilder`, exposing the scene's entities, lights, camera, and
//!   environment as an outliner, an inspector property list, diagnostics, and
//!   snapshot-based undo/redo.
//! - [`SceneEditorModule`] is a standalone editor [`Module`](ignit_app::Module)
//!   that opens a scene document in a docked UI with an outliner, inspector,
//!   diagnostics panel, and a central 3D viewport.
//! - [`preview`] inspects glTF models for the model preview and material editor:
//!   geometry statistics, world bounds, effective PBR material values/textures,
//!   import validation, a fit transform for import adjustments, and small
//!   CPU PBR-shaded model thumbnails plus skinned hover-animation frames for
//!   editor asset cards.
//! - [`SceneViewport`] is the reusable 3D preview and camera controller shared
//!   with the unified editor application. It spawns preview entities for the
//!   active scene, provides orbit and free-flight cameras, draws an
//!   anti-aliased direct transform gizmo for [`SceneTransformTool`] using
//!   [`TransformOrientation`] (world, local, or view axes), supports modal
//!   G/R/S numeric transforms, modifier-assisted multi-selection and selection
//!   isolation, draws a bright orange-yellow silhouette outline from the
//!   selected mesh geometry (or a small ring for lights), and picks entities
//!   under the pointer.
//!
//! # Standalone editor
//!
//! Add [`SceneEditorModule`] with [`SceneEditorSettings`] to an application.
//! The module installs the dock layout, top toolbar (save, viewport toggle,
//! undo/redo, entity commands, and Fly/Orbit toggle), and hot reload for the
//! active document path. Color properties in the inspector use the shared
//! swatch field and floating HSV wheel picker. The viewport always draws
//! editor icon markers for live ECS lights and positional audio components plus
//! thin trigger-volume outlines for physics sensors and triggered audio zones
//! without enabling the debug render overlay. The centre viewport is a reserved
//! dock item, so it can be tabbed, moved, closed, and reopened like any other
//! panel.
//!
//! ```no_run
//! use ignit_app::App;
//! use ignit_scene_editor::{SceneEditorModule, SceneEditorSettings};
//!
//! let app = App::new().add_module(SceneEditorModule::new(
//!     SceneEditorSettings::with_document("Assets/Scenes/my_scene.ron"),
//! ));
//! # drop(app);
//! ```
//!
//! # Documents without a window
//!
//! [`SceneEditorDocument`] works headlessly, which makes it suitable for tests,
//! tools, and hosts that provide their own chrome:
//!
//! ```
//! use ignit_procgeo::scene::SceneBuilder;
//! use ignit_scene_editor::SceneEditorDocument;
//!
//! let document = SceneEditorDocument::new(SceneBuilder::new());
//! assert!(document.scene().entities.is_empty());
//! ```

pub mod document;
pub mod gizmo;
mod markers;
pub mod module;
pub mod preview;
pub mod viewport;

pub use document::SceneEditorDocument;
pub use gizmo::{SceneGizmoLines, SceneScreenLines, register_scene_gizmo_overlay};
pub use module::{SceneEditorModule, SceneEditorSettings, SceneEditorState};
pub use preview::{
    EmbeddedTexturePreview, MaterialPreview, ModelPreviewData, ModelPreviewPart, ModelThumbnail,
    ModelThumbnailAnimation, inspect_material_preview, inspect_model, render_model_thumbnail,
    render_model_thumbnail_animation,
};
pub use viewport::{
    FlyCamera, HudTone, OrbitCamera, SceneTransformTool, SceneViewport, TransformOrientation,
    ViewportCameraControls, ViewportCameraMode, ViewportPick,
};

/// Ensures resources used by the scene viewport's always-on source markers
/// exist in `ecs`.
///
/// Installs an empty [`ignit_physics::PhysicsSourceMarkers3D`] when missing so
/// an active 3D physics backend can mirror its collider poses for editor
/// visualization.
pub fn ensure_editor_marker_resources(ecs: &mut ignit_ecs::World) {
    crate::markers::ensure_source_marker_resources(ecs);
}
