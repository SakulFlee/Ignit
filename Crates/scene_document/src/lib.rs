//! Unified versioned scene documents for 3D procedural, 2D, and UI scenes.
//!
//! This crate owns the [`SceneDocument`] envelope that combines the existing
//! 3D `ignit_procgeo::scene::SceneBuilder`, the serializable 2D scene model in
//! `ignit_2d::document`, and `ignit_ui::UiDocument` under one versioned format.
//! It also provides ordered layer references ([`SceneLayer`]) and a
//! data-level resolver ([`resolve_scene_document`]) that validates missing
//! targets, invalid paths, duplicate IDs, self-references, and cycles.
//!
//! The [`Scene2DEditorDocument`] implements `ignit_editor::EditorDocument`
//! for 2D scenes, including outliner rows, property descriptors, structural
//! commands, selection, diagnostics, snapshot undo, and saving/loading through
//! the unified envelope.
//!
//! # Canonical format
//!
//! Documents serialize as:
//!
//! ```ron
//! (
//!     version: 1,
//!     kind: Scene3D,
//!     content: Scene3D((
//!         entities: [],
//!         materials: {},
//!     )),
//!     layers: [
//!         (
//!             id: "props",
//!             label: Some("Props"),
//!             path: "Scenes/props.ron",
//!             visible: true,
//!         ),
//!     ],
//! )
//! ```
//!
//! `version`, `kind`, `content`, and `layers` use the same RON/JSON/TOML/YAML
//! dispatch as other engine documents through
//! [`ignit_serialization::DocumentFormat`]. `kind` is explicit and must agree
//! with the tagged `content` variant.
//!
//! # Backward compatibility
//!
//! Legacy `SceneBuilder(...)`/3D scene files load as [`SceneKind::Scene3D`],
//! and legacy `UiDocument(...)` or `.ui.<format>` files load as
//! [`SceneKind::Ui`]. Saving always writes the canonical unified envelope in
//! the target path's format.
//!
//! # Why a separate crate
//!
//! `ignit_procgeo` is a 3D procedural geometry and scene-data crate; placing
//! UI documents or 2D scene models there would make the low-level geometry
//! crate depend on the ECS-backed UI stack and the 2D renderer types. This
//! crate is the integration layer above those document crates, while the
//! serializable 2D model lives in `ignit_2d::document` where its geometry and
//! camera conversions can stay local and Rapier-free.
//!
//! # Example
//!
//! ```
//! use ignit_procgeo::scene::SceneBuilder;
//! use ignit_scene_document::{SceneDocument, SceneKind, SceneLayer};
//! use ignit_2d::document::{Scene2D, Scene2DShape, Scene2DShapeKind};
//! use ignit_serialization::DocumentFormat;
//!
//! let mut scene_2d = Scene2D::default();
//! scene_2d.shapes.push(Scene2DShape::new(
//!     Scene2DShapeKind::Rect,
//!     [2.0, 1.0],
//!     [1.0, 0.5, 0.0, 1.0],
//! ));
//!
//! let document = SceneDocument::scene_2d(scene_2d)
//!     .with_layer(SceneLayer::new("background", "Scenes/background.ron"));
//! assert_eq!(document.kind(), SceneKind::Scene2D);
//!
//! let source = document.to_source(DocumentFormat::Json).unwrap();
//! let parsed = SceneDocument::from_source(&source, DocumentFormat::Json).unwrap();
//! assert_eq!(parsed.as_scene_2d().unwrap().shapes.len(), 1);
//!
//! // Legacy 3D files still load as 3D documents.
//! let legacy = SceneDocument::from_ron("(entities: [], materials: {})").unwrap();
//! assert_eq!(legacy.kind(), SceneKind::Scene3D);
//! # let _ = SceneBuilder::new();
//! ```

pub mod compose;
pub mod document;
pub mod layers;
pub mod loader;
pub mod overlay;
pub mod scene_2d_document;
pub mod ui_layers;

pub use compose::{ComposedScene, ComposedSource, compose_resolved_scene};
pub use document::{
    SCENE_DOCUMENT_VERSION, SceneContent, SceneDocument, SceneDocumentError, SceneKind, SceneLayer,
    is_legacy_ui_path, validate_scene_layers,
};
pub use ignit_2d::document::{
    DEFAULT_SCENE_2D_PIXELS_PER_METER, DEFAULT_SCENE_2D_RATE_HZ, Scene2D, Scene2DCamera,
    Scene2DCameraProjection, Scene2DClipRect, Scene2DCollider, Scene2DMotion, Scene2DPhysics,
    Scene2DPhysicsSettings, Scene2DShape, Scene2DShapeKind, Scene2DTransform,
};
pub use layers::{
    LAYER_SELECTION_PREFIX, is_layer_selected, layer_selection_id, parse_layer_selection_id,
    selected_layer, unique_layer_id,
};
pub use loader::{
    MemorySceneSource, ResolvedLayer, ResolvedScene, SceneDocumentSource, resolve_scene_document,
    resolve_scene_document_data, resolve_scene_document_from_file_manager,
};
pub use overlay::{
    AppliedOverlay, OverlayError, OverlaySetting, SCENE_OVERLAY_VERSION, Scene2DOverlay,
    Scene3DOverlay, SceneOverlay, SceneOverlayContent, SceneOverlaySource,
};
pub use scene_2d_document::{
    SCENE_2D_CAMERA_ID, SCENE_2D_PHYSICS_ID, SCENE_2D_SCENE_ID, Scene2DEditorDocument,
};
pub use ui_layers::{
    SpawnedUiLayer, apply_ui_layer_views, collect_visible_ui_layers, has_visible_ui_layers,
    spawn_resolved_ui_layers, spawn_scene_ui_layers, supports_ui_layers,
};
