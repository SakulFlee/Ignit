//! WGSL shader nodes for 2D rendering in the Ignit engine.
//!
//! [`shader_2d_library`] registers building blocks for 2D shapes, UI, and
//! SDF text: vertex input/output structs, the 2D transform helper, and color,
//! texture, and SDF-text fragment colors. Register the library in a
//! [`ignit_shader_preprocessor::NodeRegistry`] and resolve nodes through a
//! [`ignit_shader_preprocessor::ShaderBuilder`].
//!
//! ```
//! use std::sync::Arc;
//! use ignit_shader_2d::shader_2d_library;
//! use ignit_shader_preprocessor::{NodeRegistry, ShaderBuilder};
//!
//! let mut registry = NodeRegistry::new();
//! registry.register_library(&shader_2d_library()).unwrap();
//! let mut builder = ShaderBuilder::new(Arc::new(registry));
//! builder.add_node("vertex_2d_input").unwrap();
//! assert!(!builder.build().is_empty());
//! ```
//! # Shader 2D Module
//!
//! WGSL shader nodes for 2D rendering in the Ignit engine.
//!
//! Provides vertex and fragment shader building blocks for:
//! - 2D shape rendering (colored, textured)
//! - UI rendering
//! - Text rendering (SDF)
#![warn(missing_docs)]

use ignit_shader_preprocessor::{NodeLibrary, ShaderNode};

/// Returns the 2D shader node library.
///
/// Register this library with the global node registry to make
/// 2D shader nodes available for shader assembly.
pub fn shader_2d_library() -> NodeLibrary {
    let mut lib = NodeLibrary::new("ignit_shader_2d");

    lib.add(ShaderNode::new(
        "vertex_2d_input",
        include_str!("wgsl/vertex_2d_input.wgsl"),
    ));

    lib.add(ShaderNode::new(
        "vertex_2d_output",
        include_str!("wgsl/vertex_2d_output.wgsl"),
    ));

    lib.add(ShaderNode::new(
        "vertex_2d_transform",
        include_str!("wgsl/vertex_2d_transform.wgsl"),
    ));

    lib.add(ShaderNode::new(
        "fragment_2d_color",
        include_str!("wgsl/fragment_2d_color.wgsl"),
    ));

    lib.add(ShaderNode::new(
        "fragment_2d_texture",
        include_str!("wgsl/fragment_2d_texture.wgsl"),
    ));

    lib.add(ShaderNode::new(
        "fragment_sdf_text",
        include_str!("wgsl/fragment_sdf_text.wgsl"),
    ));

    lib
}
