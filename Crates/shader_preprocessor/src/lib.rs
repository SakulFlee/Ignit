//! Named WGSL shader-node registry and source assembler.
//!
//! A [`ShaderNode`] declares a WGSL snippet with dependencies on other named
//! nodes. [`NodeRegistry`] stores nodes globally or locally, and [`ShaderBuilder`]
//! resolves dependencies, orders the snippets, and emits assembled WGSL source.
//! [`NodeLibrary`] groups nodes for registration by upstream crates.
//!
//! ```
//! use std::sync::Arc;
//! use ignit_shader_preprocessor::{NodeLibrary, NodeRegistry, ShaderBuilder, ShaderNode};
//!
//! let mut library = NodeLibrary::new("demo");
//! library.add(ShaderNode::new("base", "fn base() -> f32 { 1.0 }"));
//! library.add(
//!     ShaderNode::new("derived", "fn derived() -> f32 { base() }").with_deps(["base"]),
//! );
//!
//! let mut registry = NodeRegistry::new();
//! registry.register_library(&library).unwrap();
//!
//! let mut builder = ShaderBuilder::new(Arc::new(registry));
//! builder.add_node("derived").unwrap();
//! let source = builder.build();
//! assert!(source.find("fn base").unwrap() < source.find("fn derived").unwrap());
//! ```
#![warn(missing_docs)]

mod builder;
mod error;
mod library;
mod node;
mod registry;

pub use builder::*;
pub use error::ShaderPreprocessorError;
pub use library::*;
pub use node::*;
pub use registry::*;

#[cfg(test)]
mod tests;
