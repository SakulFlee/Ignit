use std::hash::Hash;

use ignit_vertex::Vertex;

/// CPU-side mesh data used to build a [`Mesh`](crate::Mesh) and as a cache key.
#[derive(Debug, Clone, Eq)]
pub struct MeshDescriptor {
    /// Interleaved vertex data.
    pub vertices: Vec<Vertex>,
    /// `u32` triangle indices into `vertices`.
    pub indices: Vec<u32>,
}

impl MeshDescriptor {
    /// Creates a mesh descriptor from vertices and triangle indices.
    pub fn new(vertices: Vec<Vertex>, indices: Vec<u32>) -> Self {
        Self { vertices, indices }
    }
}

impl PartialEq for MeshDescriptor {
    fn eq(&self, other: &Self) -> bool {
        // First compare lengths
        if self.vertices.len() != other.vertices.len() || self.indices.len() != other.indices.len()
        {
            return false;
        }

        // Then compare the actual data
        self.vertices == other.vertices && self.indices == other.indices
    }
}

impl Hash for MeshDescriptor {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.vertices.hash(state);
        self.indices.hash(state);
    }
}
