//! Unified editor application: one process and one shell for UI and scene
//! documents.
//!
//! The document-specific crates keep their own standalone editor modules. This
//! crate composes their documents into a single chrome with shared outliner,
//! inspector, and diagnostics panels, and switches the centre viewport between
//! the UI canvas and the 3D scene.

pub mod module;

pub use module::{EditorAppModule, EditorAppSettings, EditorAppState};
