//! Vertex format and wgpu vertex-buffer layouts.
//!
//! [`Vertex`] stores position, normal, tangent, bitangent, and UV channels in
//! the interleaved layout expected by engine shaders. Use
//! [`Vertex::complex_vertex_buffer_layout_descriptor`] with full PBR meshes or
//! [`Vertex::simple_vertex_buffer_layout_descriptor`] when only positions are
//! uploaded.
//!
//! ```
//! use cgmath::{Vector2, Vector3};
//! use ignit_vertex::Vertex;
//!
//! let vertex = Vertex::new(
//!     Vector3::new(0.0, 0.0, 0.0),
//!     Vector3::new(0.0, 0.0, 1.0),
//!     Vector3::new(1.0, 0.0, 0.0),
//!     Vector2::new(0.0, 0.0),
//! );
//! assert_eq!(vertex.to_bytes().len(), Vertex::BYTE_SIZE);
//! ```
#![warn(missing_docs)]

use std::{hash::Hash, mem::size_of};

use cgmath::{Vector2, Vector3, num_traits::Float};
use wgpu::{VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

/// One mesh vertex in the engine's interleaved PBR vertex format.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertex {
    /// Local-space position.
    pub position: Vector3<f32>,
    /// Surface normal, usually normalized.
    pub normal: Vector3<f32>,
    /// Tangent along the U texture axis.
    pub tangent: Vector3<f32>,
    /// Bitangent along the V texture axis.
    pub bitangent: Vector3<f32>,
    /// Texture coordinates.
    pub uv: Vector2<f32>,
}

impl Vertex {
    /// Size of one vertex in bytes, matching [`Vertex::to_bytes`].
    pub const BYTE_SIZE: usize = 14 * std::mem::size_of::<f32>();

    /// Vertex-buffer layout for the full 14-float interleaved vertex,
    /// exposing position, normal, tangent, bitangent, and UV at shader
    /// locations 0 through 4.
    pub fn complex_vertex_buffer_layout_descriptor() -> VertexBufferLayout<'static> {
        VertexBufferLayout {
            array_stride: size_of::<[f32; 3 * 4 + 2]>() as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: &[
                // Position
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x3,
                },
                // Normal
                VertexAttribute {
                    offset: size_of::<[f32; 3]>() as u64,
                    shader_location: 1,
                    format: VertexFormat::Float32x3,
                },
                // Tangent
                VertexAttribute {
                    offset: size_of::<[f32; 3 * 2]>() as u64,
                    shader_location: 2,
                    format: VertexFormat::Float32x3,
                },
                // Bitangent
                VertexAttribute {
                    offset: size_of::<[f32; 3 * 3]>() as u64,
                    shader_location: 3,
                    format: VertexFormat::Float32x3,
                },
                // UV
                VertexAttribute {
                    offset: size_of::<[f32; 3 * 4]>() as u64,
                    shader_location: 4,
                    format: VertexFormat::Float32x2,
                },
            ],
        }
    }

    /// Minimal vertex-buffer layout containing only a `Float32x3` position at
    /// shader location 0.
    pub fn simple_vertex_buffer_layout_descriptor() -> VertexBufferLayout<'static> {
        VertexBufferLayout {
            array_stride: size_of::<[f32; 3]>() as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: &[
                // Position
                VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: VertexFormat::Float32x3,
                },
            ],
        }
    }

    /// Creates a vertex and derives its bitangent from `normal × tangent`.
    pub fn new(
        position: Vector3<f32>,
        normal: Vector3<f32>,
        tangent: Vector3<f32>,
        uv: Vector2<f32>,
    ) -> Self {
        Self {
            position,
            normal,
            tangent,
            bitangent: Self::calculate_binormal(tangent, normal),
            uv,
        }
    }

    /// Creates a vertex with an explicit bitangent.
    pub fn new_with_bitangent(
        position: Vector3<f32>,
        normal: Vector3<f32>,
        tangent: Vector3<f32>,
        bitangent: Vector3<f32>,
        uv: Vector2<f32>,
    ) -> Self {
        Self {
            position,
            normal,
            tangent,
            bitangent,
            uv,
        }
    }

    /// Computes the bitangent/binormal as `normal × tangent`.
    pub fn calculate_binormal(tangent: Vector3<f32>, normal: Vector3<f32>) -> Vector3<f32> {
        normal.cross(tangent)
    }

    /// Serializes the vertex into 56 little-endian bytes matching
    /// [`Vertex::BYTE_SIZE`] and the complex vertex layout.
    pub fn to_bytes(&self) -> Vec<u8> {
        [
            self.position.x.to_le_bytes(),
            self.position.y.to_le_bytes(),
            self.position.z.to_le_bytes(),
            self.normal.x.to_le_bytes(),
            self.normal.y.to_le_bytes(),
            self.normal.z.to_le_bytes(),
            self.tangent.x.to_le_bytes(),
            self.tangent.y.to_le_bytes(),
            self.tangent.z.to_le_bytes(),
            self.bitangent.x.to_le_bytes(),
            self.bitangent.y.to_le_bytes(),
            self.bitangent.z.to_le_bytes(),
            self.uv.x.to_le_bytes(),
            self.uv.y.to_le_bytes(),
        ]
        .concat()
    }
}

/// Note: This ignores that f32 can't be Eq'd by default due to NaN.
/// Vertices should **never** be using NaN.
impl Eq for Vertex {}

impl Hash for Vertex {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.position.x.integer_decode().hash(state);
        self.position.y.integer_decode().hash(state);
        self.position.z.integer_decode().hash(state);

        self.normal.x.integer_decode().hash(state);
        self.normal.y.integer_decode().hash(state);
        self.normal.z.integer_decode().hash(state);

        self.tangent.x.integer_decode().hash(state);
        self.tangent.y.integer_decode().hash(state);
        self.tangent.z.integer_decode().hash(state);

        self.bitangent.x.integer_decode().hash(state);
        self.bitangent.y.integer_decode().hash(state);
        self.bitangent.z.integer_decode().hash(state);

        self.uv.x.integer_decode().hash(state);
        self.uv.y.integer_decode().hash(state);
    }
}

/// A `Vertex` is already realized after describing it.
/// Thus, it's both a _descriptor_ and a _realization_.
///
/// # Why?
/// _Realizing_ a _descriptor_ involves **creating** (or: generating) the given resource and commonly putting the result into a e.g. Buffer to be used by the GPU at some point.
///
/// It doesn't make sense to have a buffer per-vertex, rather bundle them together into a **Model**.
/// Furthermore, there isn't really any conversion or creation happening.
/// The `Vertex` is already completely realized as it is described.
///
/// This certainly is a unique case!
pub type VertexDescriptor = Vertex;
