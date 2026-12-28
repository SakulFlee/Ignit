//! Procedural geometry and serialized scene descriptions for Ignit.
//!
//! This crate is the bridge between authored scene data and renderable meshes.
//! It has three main parts:
//!
//! - [`shapes`] contains pure mesh generators that turn primitive parameters
//!   into an [`ignit_mesh::MeshDescriptor`] with positions, normals, tangents,
//!   UVs, and triangle indices.
//! - [`shape::Shape`] is the small trait implemented by generator types that
//!   want to expose a mesh plus a display name.
//! - [`scene`] defines the serializable scene document: [`scene::SceneBuilder`]
//!   groups procedural entities, materials, glTF models, transform groups,
//!   lights, audio sources and zones, a camera, and environment settings.
//!   Groups, entities, and models can form a parent hierarchy with
//!   [`scene::SceneBuilder::set_parent`]. Each entity can opt into physics with
//!   [`scene::ScenePhysics`] and [`scene::SceneCollider`].
//!
//! Use this crate when building demo scenes, editor documents, or runtime
//! level descriptions without hand-authoring mesh buffers. The scene document
//! round-trips through any `ignit_serialization::DocumentFormat` (RON, JSON,
//! TOML, or YAML); RON is the canonical format.
//!
//! # Example
//!
//! ```
//! use ignit_procgeo::scene::{
//!     EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
//! };
//! use ignit_procgeo::shapes;
//!
//! let mut scene = SceneBuilder::new();
//! scene.add_material(
//!     "red",
//!     SceneMaterial::Color {
//!         albedo: [1.0, 0.0, 0.0, 1.0],
//!         metallic: 0.0,
//!         roughness: 0.5,
//!     },
//! );
//! scene.add_entity(EntityDescriptor {
//!     id: None,
//!     label: Some("Cube".into()),
//!     shape: SceneShape::Box {
//!         size: [1.0, 1.0, 1.0],
//!     },
//!     material: "red".into(),
//!     transform: TransformDef::default(),
//!     material_override: None,
//!     physics: None,
//! });
//!
//! let built = scene.build();
//! assert_eq!(built.len(), 1);
//!
//! let mesh = shapes::icosphere(1.0, 2);
//! assert!(!mesh.vertices.is_empty());
//! ```

/// Scene documents, materials, lighting, audio, cameras, and per-entity physics
/// metadata.
pub mod scene;
/// The [`shape::Shape`] trait for named mesh generators.
pub mod shape;
/// Procedural mesh generators for primitive shapes.
pub mod shapes;
