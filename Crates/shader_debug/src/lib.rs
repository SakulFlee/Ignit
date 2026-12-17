//! Style shaders for debug and overlay rendering.
//!
//! The wireframe material is assembled from engine vertex/instance node
//! libraries plus a small entrypoint source; [`wireframe_descriptor`] returns a
//! ready [`MaterialShaderDescriptor`] with line-list topology and no culling.
//! [`debug_library`] exists for symmetry with the other shader crates and is
//! currently empty.
//!
//! ```
//! use ignit_shader_debug::wireframe_descriptor;
//!
//! let descriptor = wireframe_descriptor();
//! assert_eq!(descriptor.primitive_topology, wgpu::PrimitiveTopology::LineList);
//! assert!(descriptor.cull_mode.is_none());
//! ```
//! # Debug/Overlay Shader Module
//!
//! Style shaders for debug/overlay rendering (e.g. wireframes). These assemble
//! full material shaders from the reusable engine/math node libraries plus a
//! small shader-specific entrypoint.
#![warn(missing_docs)]

use ignit_material_shader::{MaterialShaderDescriptor, VertexStageLayout};
use ignit_shader_preprocessor::NodeLibrary;
use wgpu::{PolygonMode, PrimitiveTopology};

/// The root node names that assemble the wireframe shader.
pub const WIREFRAME_NODES: &[&str] = &[
    "camera_uniform",
    "vertex_data_simple",
    "instance_data",
    "fragment_data",
];

/// Builds a wireframe [`MaterialShaderDescriptor`].
pub fn wireframe_descriptor() -> MaterialShaderDescriptor {
    MaterialShaderDescriptor {
        name: Some("Wireframe Material Shader".to_string()),
        nodes: WIREFRAME_NODES,
        raw_source: Some(include_str!("wgsl/wireframe_entrypoints.wgsl").into()),
        vertex_stage_layouts: Some(vec![
            VertexStageLayout::SimpleVertexData,
            VertexStageLayout::InstanceData,
        ]),
        primitive_topology: PrimitiveTopology::LineList,
        polygon_mode: PolygonMode::Fill,
        cull_mode: None,
        depth_stencil: true,
        ..MaterialShaderDescriptor::default()
    }
}

/// Returns the debug shader node library (currently empty aside from any
/// future debug-specific nodes). Kept for API symmetry with other shader
/// crates; wireframe reuses the engine/math libraries.
pub fn debug_library() -> NodeLibrary {
    NodeLibrary::new("ignit_shader_debug")
}
