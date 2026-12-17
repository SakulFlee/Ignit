use crate::shapes::plane;
use cgmath::Vector2;
use ignit_mesh::MeshDescriptor;

/// Generates a flat grid lying in the XZ plane and facing +Y.
///
/// `width` and `depth` are the full extents along X and Z. The generator reuses
/// the plane tessellation with `cols.max(rows)` subdivisions per axis, so the
/// result is a square subdivision count rather than independently sized cells.
pub fn grid(width: f32, depth: f32, cols: u32, rows: u32) -> MeshDescriptor {
    let subdivisions = cols.max(rows);
    plane(Vector2::new(width, depth), subdivisions)
}
