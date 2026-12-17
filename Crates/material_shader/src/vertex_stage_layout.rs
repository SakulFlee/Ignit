use ignit_instance::Instance;
use ignit_vertex::Vertex;
use wgpu::VertexBufferLayout;

/// Vertex-buffer layout preset or custom layout bound to a material pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VertexStageLayout {
    /// Position-only [`ignit_vertex::Vertex`] layout.
    SimpleVertexData,
    /// Full position/normal/tangent/bitangent/UV vertex layout.
    ComplexVertexData,
    /// Per-instance model-matrix layout from [`ignit_instance::Instance`].
    InstanceData,
    /// Caller-supplied wgpu vertex-buffer layout.
    Custom(VertexBufferLayout<'static>),
}

impl VertexStageLayout {
    /// Expands this preset into a wgpu vertex-buffer layout.
    pub fn vertex_buffer_layout(self) -> VertexBufferLayout<'static> {
        match self {
            VertexStageLayout::SimpleVertexData => Vertex::simple_vertex_buffer_layout_descriptor(),
            VertexStageLayout::ComplexVertexData => {
                Vertex::complex_vertex_buffer_layout_descriptor()
            }
            VertexStageLayout::InstanceData => Instance::vertex_buffer_layout_descriptor(),
            VertexStageLayout::Custom(vertex_buffer_layout) => vertex_buffer_layout,
        }
    }
}
