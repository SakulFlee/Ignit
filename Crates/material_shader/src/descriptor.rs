use std::sync::Arc;

use ignit_shader_core::{ShaderDescriptor, VariableType};
use wgpu::{
    BlendState, CompareFunction, Face, FrontFace, PolygonMode, PrimitiveTopology, ShaderStages,
};

use crate::VertexStageLayout;

/// Convenience alias for [`MaterialShaderDescriptor`].
pub type MaterialDescriptor = MaterialShaderDescriptor;

/// How a material handles alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlphaMode {
    /// Fully opaque; alpha is ignored.
    #[default]
    Opaque,
    /// Alpha-tested material. Stores the cutoff as `f32` bits so the descriptor
    /// remains `Eq + Hash` for the material cache.
    Mask(u32),
    /// Alpha-blended material rendered in the transparent queue.
    Blend,
}

impl AlphaMode {
    /// Creates an alpha-mask mode with the given discard cutoff.
    pub fn mask(cutoff: f32) -> Self {
        Self::Mask(cutoff.to_bits())
    }

    /// The alpha cutoff for [`AlphaMode::Mask`], or `None` otherwise.
    pub fn cutoff(self) -> Option<f32> {
        match self {
            Self::Mask(bits) => Some(f32::from_bits(bits)),
            Self::Opaque | Self::Blend => None,
        }
    }
}

/// Which render queue a material is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RenderQueue {
    /// Opaque/deferred or opaque-forward queue.
    #[default]
    Opaque,
    /// Sorted transparent queue.
    Transparent,
}

/// Describes a full material shader in terms of the node-graph shader system.
///
/// A material shader is assembled from named [`ignit_shader_preprocessor::ShaderNode`]s
/// (see [`MaterialShaderDescriptor::nodes`]) resolved against the registry,
/// optionally followed by raw WGSL (entrypoints) via
/// [`MaterialShaderDescriptor::raw_source`].
#[derive(Debug, Eq, PartialEq, Hash, Clone)]
pub struct MaterialShaderDescriptor {
    /// Optional debug label for the shader module and pipelines.
    pub name: Option<String>,
    /// Root node names making up the shader (resolved against the registry).
    pub nodes: &'static [&'static str],
    /// Optional raw WGSL appended after the nodes (e.g. the vertex/fragment
    /// entrypoints). Owned so both `include_str!` and runtime-concatenated
    /// sources are supported.
    pub raw_source: Option<Arc<str>>,
    /// Bind-group variable declarations in binding order.
    pub variables: Vec<VariableType>,
    /// Vertex entrypoint name in the assembled WGSL.
    pub entrypoint_vertex: &'static str,
    /// Forward fragment entrypoint name in the assembled WGSL.
    pub entrypoint_fragment: &'static str,
    /// Optional G-buffer fragment entrypoint. Materials without it stay on the
    /// forward path.
    pub entrypoint_fragment_gbuffer: Option<&'static str>,
    /// Optional source for a dedicated shadow module. Shadow pipelines bind
    /// the material layout at group 0 and the light matrix at group 1.
    pub shadow_source: Option<Arc<str>>,
    /// Vertex entrypoint name in [`Self::shadow_source`], if it is set.
    pub entrypoint_vertex_shadow: Option<&'static str>,
    /// Fragment entrypoint name in [`Self::shadow_source`], if it is set.
    pub entrypoint_fragment_shadow: Option<&'static str>,
    /// Vertex-buffer layouts bound in order, or no vertex buffers when `None`.
    pub vertex_stage_layouts: Option<Vec<VertexStageLayout>>,
    /// Primitive topology used for draw calls.
    pub primitive_topology: PrimitiveTopology,
    /// Winding order treated as front-facing.
    pub front_face_order: FrontFace,
    /// Back-face culling mode; `None` disables culling.
    pub cull_mode: Option<Face>,
    /// Polygon fill/line/point mode.
    pub polygon_mode: PolygonMode,
    /// Whether the pipeline carries a `Depth32Float` depth-stencil attachment.
    pub depth_stencil: bool,
    /// Alpha handling mode.
    pub alpha_mode: AlphaMode,
    /// Color blend state for the forward pipeline.
    pub blend: BlendState,
    /// Whether the forward pipeline writes depth.
    pub depth_write: bool,
    /// Depth comparison function for the forward pipeline.
    pub depth_compare: CompareFunction,
    /// Queue used to sort and schedule this material.
    pub render_queue: RenderQueue,
    /// Whether this material is eligible for shadow passes.
    pub cast_shadows: bool,
    /// Whether this material samples shadow maps.
    pub receive_shadows: bool,
}

impl ShaderDescriptor for MaterialShaderDescriptor {
    fn name(&self) -> Option<String> {
        self.name.clone()
    }

    fn nodes(&self) -> &[&str] {
        self.nodes
    }

    fn raw_source(&self) -> Option<Arc<str>> {
        self.raw_source.clone()
    }

    fn variables(&self) -> Option<&Vec<VariableType>> {
        Some(&self.variables)
    }

    fn stages(&self) -> ShaderStages {
        ShaderStages::VERTEX_FRAGMENT
    }
}

impl Default for MaterialShaderDescriptor {
    fn default() -> Self {
        Self {
            name: Some("Default Material Shader".to_string()),
            nodes: &[],
            raw_source: Some(Arc::from(include_str!("default_shader.wgsl"))),
            variables: Vec::new(),
            entrypoint_vertex: "entrypoint_vertex",
            entrypoint_fragment: "entrypoint_fragment",
            entrypoint_fragment_gbuffer: None,
            shadow_source: None,
            entrypoint_vertex_shadow: None,
            entrypoint_fragment_shadow: None,
            vertex_stage_layouts: Some(vec![
                VertexStageLayout::SimpleVertexData,
                VertexStageLayout::InstanceData,
            ]),
            primitive_topology: PrimitiveTopology::TriangleList,
            front_face_order: FrontFace::Ccw,
            cull_mode: Some(Face::Front),
            polygon_mode: PolygonMode::Fill,
            depth_stencil: true,
            alpha_mode: AlphaMode::Opaque,
            blend: BlendState::REPLACE,
            depth_write: true,
            depth_compare: CompareFunction::Less,
            render_queue: RenderQueue::Opaque,
            cast_shadows: true,
            receive_shadows: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_opaque_and_depth_tested() {
        let descriptor = MaterialShaderDescriptor::default();

        assert_eq!(descriptor.alpha_mode, AlphaMode::Opaque);
        assert_eq!(descriptor.render_queue, RenderQueue::Opaque);
        assert_eq!(descriptor.blend, BlendState::REPLACE);
        assert!(descriptor.depth_write);
        assert_eq!(descriptor.depth_compare, CompareFunction::Less);
        assert!(descriptor.cast_shadows);
        assert!(descriptor.receive_shadows);
    }

    #[test]
    fn alpha_mask_stores_cutoff_as_bits() {
        let mode = AlphaMode::mask(0.25);

        assert_eq!(mode.cutoff(), Some(0.25));
    }
}
