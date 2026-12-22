use cgmath::{InnerSpace, Vector2};
use ignit_mesh::{MeshDescriptor, Vertex};

/// Generates a procedural heightfield terrain in the XZ plane.
///
/// The terrain is centred on the origin and its vertical range spans
/// `[-height/2, height/2]`. Heights use deterministic multi-octave value
/// noise derived from `seed`, evaluated through finite differences for smooth
/// normals. `subdivisions` is clamped to at least two cells per axis.
pub fn terrain(
    width: f32,
    depth: f32,
    height: f32,
    subdivisions: u32,
    seed: u32,
) -> MeshDescriptor {
    let cells = subdivisions.max(2);
    let n = cells + 1;
    let mut vertices = Vec::with_capacity((n * n) as usize);
    let step_u = 1.0 / cells as f32;
    let step_world_x = width / cells as f32;
    let step_world_z = depth / cells as f32;
    for iz in 0..=cells {
        let v = iz as f32 / cells as f32;
        for ix in 0..=cells {
            let u = ix as f32 / cells as f32;
            let y = (height_sample(u, v, seed) - 0.5) * height;
            let (hl, hr) = (
                height_sample((u - step_u).clamp(0.0, 1.0), v, seed) * height,
                height_sample((u + step_u).clamp(0.0, 1.0), v, seed) * height,
            );
            let (hd, hu) = (
                height_sample(u, (v - step_u).clamp(0.0, 1.0), seed) * height,
                height_sample(u, (v + step_u).clamp(0.0, 1.0), seed) * height,
            );
            let dhdx = (hr - hl) / (2.0 * step_world_x.max(1.0e-4));
            let dhdz = (hu - hd) / (2.0 * step_world_z.max(1.0e-4));
            let normal = cgmath::Vector3::new(-dhdx, 1.0, -dhdz).normalize();
            let tangent = cgmath::Vector3::new(1.0, dhdx, 0.0).normalize();
            let position = cgmath::Vector3::new((u - 0.5) * width, y, (v - 0.5) * depth);
            vertices.push(Vertex::new(position, normal, tangent, Vector2::new(u, v)));
        }
    }
    let mut indices = Vec::with_capacity((cells * cells * 6) as usize);
    for iz in 0..cells {
        for ix in 0..cells {
            let i0 = iz * n + ix;
            let i1 = i0 + 1;
            let i2 = i0 + n;
            let i3 = i2 + 1;
            indices.extend_from_slice(&[i0, i3, i2, i0, i1, i3]);
        }
    }
    MeshDescriptor::new(vertices, indices)
}

fn height_sample(u: f32, v: f32, seed: u32) -> f32 {
    let seed = seed as f32;
    let mut total = 0.0;
    let mut amplitude = 1.0;
    let mut frequency = 1.0;
    let mut weight = 0.0;
    for octave in 0..4 {
        let phase = seed * 0.137 + octave as f32 * 1.71;
        let x = u * frequency * std::f32::consts::TAU;
        let z = v * frequency * std::f32::consts::TAU;
        let noise = (x + phase).sin() * (z * 0.5 + phase * 0.7).cos()
            + 0.5 * (x * 1.7 + z * 0.8 + phase * 1.3).sin();
        total += noise * amplitude;
        weight += amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    ((total / weight) * 0.5 + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_is_deterministic_and_faces_up() {
        let a = terrain(10.0, 8.0, 2.0, 4, 7);
        let b = terrain(10.0, 8.0, 2.0, 4, 7);
        assert_eq!(a, b);
        assert_eq!(a.vertices.len(), 25);
        assert_eq!(a.indices.len(), 4 * 4 * 6);
        assert!(a.vertices.iter().all(|vertex| vertex.normal.y > 0.0));
        assert!(
            a.vertices
                .iter()
                .all(|vertex| vertex.position.y >= -1.0 && vertex.position.y <= 1.0)
        );
        for triangle in a.indices.chunks_exact(3) {
            let p0 = a.vertices[triangle[0] as usize].position;
            let p1 = a.vertices[triangle[1] as usize].position;
            let p2 = a.vertices[triangle[2] as usize].position;
            let normal = (p1 - p0).cross(p2 - p0);
            assert!(
                normal.y < 0.0,
                "front-face winding must match the upward-facing plane convention: {normal:?}"
            );
        }
    }
}
