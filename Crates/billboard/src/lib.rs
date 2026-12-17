//! Camera-facing textured billboards.
//!
//! Billboard components are realized into ordinary models, so they reuse the
//! renderer's opaque/deferred path, forward transparency queue, depth testing,
//! shadow filtering and sorted transparent draws.
//!
//! A [`Billboard`] component stores position, size, pivot, rotation, mode, and
//! material. [`BillboardModule`] realizes it into a normal
//! [`ModelDescriptor`](ignit_ecs_bridge::ModelDescriptor): the shared unit quad
//! mesh (or a custom mesh), a camera-facing instance transform, and the
//! billboard material. Because the result is an ordinary model it uses the
//! renderer's existing opaque/deferred, transparent, depth, and sorting paths.
//! [`Text`] components rebuild the generated glyph mesh and atlas material
//! when edited; [`SharedTextAtlas`] lets several labels share one SDF atlas and
//! material per style.
//!
//! ```
//! use cgmath::Vector2;
//! use ignit_billboard::Billboard;
//!
//! let billboard = Billboard::default().with_size(Vector2::new(2.0, 1.0));
//! assert_eq!(billboard.size, Vector2::new(2.0, 1.0));
//! ```
#![warn(missing_docs)]

mod component;
pub use component::{Billboard, BillboardMode};

mod material;

mod system;
pub use system::BillboardModule;

mod text;
pub use text::{
    SharedTextAtlas, Text, text_billboard, text_billboard_with_atlas,
    text_billboard_with_background,
};
