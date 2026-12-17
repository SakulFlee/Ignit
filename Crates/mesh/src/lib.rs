//! Mesh descriptors, GPU vertex/index buffers, and local-space bounds.
//!
//! [`MeshDescriptor`] holds CPU vertices and indices. [`Mesh`] uploads them to
//! GPU vertex and index buffers, computes a [`BoundingSphere`] and
//! [`BoundingBox`], and records whether the surface is open.
//!
//! ```
//! use cgmath::{Vector2, Vector3};
//! use ignit_mesh::{MeshDescriptor, Vertex};
//!
//! let vertices = vec![
//!     Vertex::new(
//!         Vector3::new(0.0, 0.0, 0.0),
//!         Vector3::new(0.0, 0.0, 1.0),
//!         Vector3::new(1.0, 0.0, 0.0),
//!         Vector2::new(0.0, 0.0),
//!     ),
//!     Vertex::new(
//!         Vector3::new(1.0, 0.0, 0.0),
//!         Vector3::new(0.0, 0.0, 1.0),
//!         Vector3::new(1.0, 0.0, 0.0),
//!         Vector2::new(1.0, 0.0),
//!     ),
//!     Vertex::new(
//!         Vector3::new(0.0, 1.0, 0.0),
//!         Vector3::new(0.0, 0.0, 1.0),
//!         Vector3::new(1.0, 0.0, 0.0),
//!         Vector2::new(0.0, 1.0),
//!     ),
//! ];
//! let descriptor = MeshDescriptor::new(vertices, vec![0, 1, 2]);
//! assert_eq!(descriptor.indices.len(), 3);
//! ```
#![warn(missing_docs)]

use wgpu::{
    Buffer, BufferUsages, Device, Queue,
    util::{BufferInitDescriptor, DeviceExt},
};

pub use ignit_vertex::Vertex;

mod descriptor;
pub use descriptor::*;

mod cache;
pub use cache::*;

mod bounds;
pub use bounds::*;

mod topology;
pub use topology::has_boundary_edges;

/// A GPU-uploaded mesh with vertex/index buffers and computed local bounds.
#[derive(Debug)]
pub struct Mesh {
    vertex_buffer: Buffer,
    index_buffer: Buffer,
    index_count: u32,
    bounding_sphere: Option<BoundingSphere>,
    bounding_box: Option<BoundingBox>,
    is_open: bool,
}

impl Mesh {
    /// Creates a mesh from a [`MeshDescriptor`], uploading its vertices and
    /// indices to GPU buffers.
    pub fn from_descriptor(descriptor: &MeshDescriptor, device: &Device, _queue: &Queue) -> Self {
        Self::from_data(&descriptor.vertices, &descriptor.indices, device)
    }

    /// Creates a mesh from raw vertices and indices, computing bounds and
    /// whether the surface has boundary edges.
    pub fn from_data(vertices: &[Vertex], indices: &[u32], device: &Device) -> Self {
        let is_open = has_boundary_edges(vertices, indices);

        let vertex_buffer = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Mesh Vertex Buffer"),
            contents: &vertices
                .iter()
                .flat_map(|x| x.to_bytes())
                .collect::<Vec<u8>>(),
            usage: BufferUsages::VERTEX,
        });

        let index_buffer = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Mesh Index Buffer"),
            contents: &indices
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<u8>>(),
            usage: BufferUsages::INDEX,
        });

        let positions: Vec<_> = vertices.iter().map(|v| v.position).collect();
        let bounding_sphere = BoundingSphere::compute_from_positions(&positions);
        let bounding_box = BoundingBox::compute_from_positions(&positions);

        Self {
            vertex_buffer,
            index_buffer,
            index_count: indices.len() as u32,
            bounding_sphere,
            bounding_box,
            is_open,
        }
    }

    /// Whether the mesh has a boundary edge, meaning it is not a closed shell.
    ///
    /// Open surfaces need two-sided rasterization in the shadow pass so they
    /// still block light from whichever side the light reaches them.
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Local-space bounding sphere computed from vertex positions, or `None`
    /// for an empty mesh.
    pub fn bounding_sphere(&self) -> Option<&BoundingSphere> {
        self.bounding_sphere.as_ref()
    }

    /// Local-space axis-aligned bounding box computed from vertex positions,
    /// or `None` for an empty mesh.
    pub fn bounding_box(&self) -> Option<&BoundingBox> {
        self.bounding_box.as_ref()
    }

    /// GPU vertex buffer containing the mesh's interleaved [`Vertex`] data.
    pub fn vertex_buffer(&self) -> &Buffer {
        &self.vertex_buffer
    }

    /// GPU index buffer containing the mesh's `u32` triangle indices.
    pub fn index_buffer(&self) -> &Buffer {
        &self.index_buffer
    }

    /// Number of indices in the mesh, i.e. three per triangle.
    pub fn index_count(&self) -> u32 {
        self.index_count
    }
}
