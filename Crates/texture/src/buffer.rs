use std::num::NonZero;

use wgpu::{BufferBindingType, BufferUsages};

/// Description of a GPU buffer binding for shader variables.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct BufferDescriptor {
    /// Initial bytes written to the buffer.
    pub data: Vec<u8>,
    /// Binding type (uniform or storage).
    pub ty: BufferBindingType,
    /// wgpu buffer usage flags.
    pub usage: BufferUsages,
    /// Whether bindings into the buffer use dynamic offsets.
    pub has_dynamic_offset: bool,
    /// Minimum binding size advertised to the layout, if any.
    pub min_binding_size: Option<NonZero<u64>>,
    /// Number of bindable elements for array bindings, if any.
    pub count: Option<NonZero<u32>>,
}

impl Default for BufferDescriptor {
    /// Default is an empty Uniform.
    /// Only `data` has to be overwritten, rest can use `..Default::default()`.
    fn default() -> Self {
        Self {
            data: Vec::new(),
            ty: BufferBindingType::Uniform,
            usage: BufferUsages::UNIFORM,
            has_dynamic_offset: false,
            min_binding_size: None,
            count: None,
        }
    }
}
