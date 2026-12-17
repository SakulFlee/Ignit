//! Compute shader descriptors, compiled programs, bind groups, and pipeline cache.
//!
//! [`ComputeShaderDescriptor`] assembles WGSL from named
//! [`ignit_shader_preprocessor::ShaderNode`]s plus raw source and declares its
//! own bindings with [`ComputeBindingLayout`]. [`ComputeShaderProgram`] compiles
//! that into a pipeline layout and bind-group layout, while [`ComputeShader`]
//! realizes resources through [`ComputeBindings`] and dispatches through a
//! shared [`ComputePipelineCache`]. A program can optionally reserve group 0
//! for the engine world layout and place its own bindings at group 1.
//!
//! ```
//! use ignit_shader_compute::{ComputeBindingLayout, ComputeShaderDescriptor};
//!
//! let descriptor = ComputeShaderDescriptor {
//!     name: Some("noop".into()),
//!     nodes: &[],
//!     raw_source: Some("@compute @workgroup_size(1) fn main() {}".into()),
//!     entrypoint: "main",
//!     workgroup_size: Some([1, 1, 1]),
//!     bindings: vec![ComputeBindingLayout::storage_buffer(0, true)],
//! };
//! assert_eq!(descriptor.bindings[0].binding(), 0);
//! ```
#![warn(missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

pub use ignit_shader_core::{ShaderDescriptor, ShaderError};

mod binding;
pub use binding::*;

mod descriptor;
pub use descriptor::*;

mod error;
pub use error::*;

mod pipeline_cache;
pub use pipeline_cache::*;

mod program;
pub use program::*;

mod shader;
pub use shader::*;

static COMPUTE_PIPELINES_CREATED: AtomicU64 = AtomicU64::new(0);

/// Returns the cumulative number of compute pipelines created.
pub fn compute_pipelines_created() -> u64 {
    COMPUTE_PIPELINES_CREATED.load(Ordering::Relaxed)
}
