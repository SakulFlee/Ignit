use ignit_mesh::MeshDescriptor;

/// A procedural shape that can generate a renderable mesh and report its name.
///
/// Implementors must be thread-safe so generator instances can be shared
/// across systems or stored in resources behind an `Arc`.
pub trait Shape: Send + Sync {
    /// Generates a fresh mesh descriptor for this shape.
    fn generate(&self) -> MeshDescriptor;

    /// Returns the human-readable name used for labels and debugging.
    fn name(&self) -> &str;
}
