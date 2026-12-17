//! # Resources Module (Re-export Shim)
//!
//! This crate re-exports all resource types from their new fine-grained
//! crates — animation, cameras, meshes, models, textures, shaders, lights,
//! and world environments. It exists purely for backward compatibility with
//! older code that imported resource types from `ignit_resources`.
//!
//! New code should import directly from the specific crate (for example
//! `ignit_animation` or `ignit_world_environment`) rather than depending on
//! this shim. The flat re-exports remain available while migrating:
//!
//! ```
//! use ignit_resources::WorldEnvironmentDescriptor;
//!
//! let disabled = WorldEnvironmentDescriptor::None;
//! assert_eq!(disabled, WorldEnvironmentDescriptor::None);
//! ```
#![warn(missing_docs)]

// Flat re-exports for backward compatibility
pub use ignit_animation::*;
pub use ignit_camera::*;
pub use ignit_cull::*;
pub use ignit_ibl_brdf::*;
pub use ignit_instance::*;
pub use ignit_light::*;
pub use ignit_material_shader::*;
pub use ignit_math::{Mode, Transform, ortho_wgpu, perspective_wgpu};
pub use ignit_mesh::*;
pub use ignit_model::*;
pub use ignit_shader_compute::*;
pub use ignit_shader_core::*;
pub use ignit_shadow::*;
pub use ignit_texture::*;
pub use ignit_vertex::*;
pub use ignit_world_environment::*;

// Re-export PBR material shader types
pub use ignit_shader_pbr::*;
