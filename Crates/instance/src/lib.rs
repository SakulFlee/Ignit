//! Instanced model transforms and their vertex-buffer encoding.
//!
//! [`InstanceDescriptor`] holds a translation, rotation quaternion, and scale.
//! [`Instance`] converts that transform into a column-major 4×4 model matrix,
//! encoded as 64 bytes for an instanced vertex buffer whose layout is described
//! by [`Instance::vertex_buffer_layout_descriptor`].
//!
//! ```
//! use cgmath::{Quaternion, Vector3};
//! use ignit_instance::{Instance, InstanceDescriptor};
//!
//! let descriptor = InstanceDescriptor {
//!     position: Vector3::new(1.0, 2.0, 3.0),
//!     rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
//!     scale: Vector3::new(1.0, 1.0, 1.0),
//! };
//! let instance = Instance::from_descriptor(&descriptor);
//! assert_eq!(instance.to_buffer_data_flattened().len(), 64);
//! ```

use cgmath::Matrix4;
use wgpu::{VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

use ignit_math::Transform;

mod descriptor;
pub use descriptor::*;

/// A realized instance transform ready to be written into an instance buffer.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Instance {
    descriptor: InstanceDescriptor,
}

impl Instance {
    /// Wraps an [`InstanceDescriptor`] into a realized instance.
    pub fn from_descriptor(instance_descriptor: &InstanceDescriptor) -> Self {
        Self {
            descriptor: *instance_descriptor,
        }
    }

    /// Builds the model-space matrix as translation × rotation × scale.
    pub fn make_model_space_matrix(&self) -> Matrix4<f32> {
        let matrix_position = Matrix4::from_translation(self.descriptor.position);

        let matrix_rotation = Matrix4::from(self.descriptor.rotation);

        let matrix_scale = Matrix4::from_nonuniform_scale(
            self.descriptor.scale.x,
            self.descriptor.scale.y,
            self.descriptor.scale.z,
        );

        matrix_position * matrix_rotation * matrix_scale
    }

    /// Vertex-buffer layout for instance data: four `Float32x4` attributes at
    /// shader locations 5 through 8, stepped once per instance.
    pub fn vertex_buffer_layout_descriptor() -> VertexBufferLayout<'static> {
        const ATTRIBUTES: [VertexAttribute; 4] = [
            VertexAttribute {
                offset: 0,
                shader_location: 5,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 16,
                shader_location: 6,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 32,
                shader_location: 7,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 48,
                shader_location: 8,
                format: VertexFormat::Float32x4,
            },
        ];
        VertexBufferLayout {
            array_stride: 64,
            step_mode: VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        }
    }

    /// Vertex-buffer layout for the previous frame's instance matrix: four
    /// `Float32x4` attributes at shader locations 9 through 12, stepped once
    /// per instance.
    ///
    /// The motion-vector pass binds the current matrix at slot 1 and this
    /// previous matrix at slot 2 so vertex shaders can project the same local
    /// vertex with both transforms.
    pub fn previous_vertex_buffer_layout_descriptor() -> VertexBufferLayout<'static> {
        const ATTRIBUTES: [VertexAttribute; 4] = [
            VertexAttribute {
                offset: 0,
                shader_location: 9,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 16,
                shader_location: 10,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 32,
                shader_location: 11,
                format: VertexFormat::Float32x4,
            },
            VertexAttribute {
                offset: 48,
                shader_location: 12,
                format: VertexFormat::Float32x4,
            },
        ];
        VertexBufferLayout {
            array_stride: 64,
            step_mode: VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        }
    }

    /// Encodes a model-space matrix as 16 little-endian 4-byte columns,
    /// matching the GPU matrix layout.
    pub fn matrix_to_buffer_data(matrix: &Matrix4<f32>) -> Vec<[u8; 4]> {
        vec![
            matrix.x.x.to_le_bytes(),
            matrix.x.y.to_le_bytes(),
            matrix.x.z.to_le_bytes(),
            matrix.x.w.to_le_bytes(),
            matrix.y.x.to_le_bytes(),
            matrix.y.y.to_le_bytes(),
            matrix.y.z.to_le_bytes(),
            matrix.y.w.to_le_bytes(),
            matrix.z.x.to_le_bytes(),
            matrix.z.y.to_le_bytes(),
            matrix.z.z.to_le_bytes(),
            matrix.z.w.to_le_bytes(),
            matrix.w.x.to_le_bytes(),
            matrix.w.y.to_le_bytes(),
            matrix.w.z.to_le_bytes(),
            matrix.w.w.to_le_bytes(),
        ]
    }

    /// Flattens [`Self::matrix_to_buffer_data`] into 64 contiguous bytes.
    pub fn matrix_to_buffer_data_flattened(matrix: &Matrix4<f32>) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(64);
        Self::append_matrix_buffer_data(matrix, &mut bytes);
        bytes
    }

    /// Appends `matrix` as 64 little-endian bytes to `bytes`.
    pub fn append_matrix_buffer_data(matrix: &Matrix4<f32>, bytes: &mut Vec<u8>) {
        for column in [matrix.x, matrix.y, matrix.z, matrix.w] {
            for value in [column.x, column.y, column.z, column.w] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }

    /// Encodes the model matrix as 16 little-endian 4-byte columns, matching
    /// the GPU matrix layout.
    pub fn to_buffer_data(&self) -> Vec<[u8; 4]> {
        Self::matrix_to_buffer_data(&self.make_model_space_matrix())
    }

    /// Flattens [`to_buffer_data`](Self::to_buffer_data) into 64 contiguous
    /// bytes for an instance buffer upload.
    pub fn to_buffer_data_flattened(&self) -> Vec<u8> {
        self.to_buffer_data().into_flattened()
    }
}

impl From<&Transform> for Instance {
    fn from(value: &Transform) -> Self {
        Self {
            descriptor: value.into(),
        }
    }
}
