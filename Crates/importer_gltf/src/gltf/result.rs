use ignit_camera::CameraDescriptor;
use ignit_light::LightDescriptor;
use ignit_math::Transform;
use ignit_model::ModelDescriptor;
use std::error::Error;
use std::sync::Arc;

use ignit_animation::AnimationClip;

/// A collider derived from an imported model.
///
/// This is deliberately backend-neutral so it can be mapped onto
/// `ignit_physics_3d::Collider3D` without making the importer depend on Rapier.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedCollider3D {
    /// Model label plus an instance suffix.
    pub label: String,
    /// Local half extents in metres.
    pub half_extents: [f32; 3],
    /// World-space centre of the collider.
    pub position: [f32; 3],
    /// World-space rotation as `[w, x, y, z]`.
    pub rotation: [f32; 4],
}

/// Everything produced by a glTF import, including partial failures.
///
/// The importer keeps going when individual targets fail, collecting
/// [`Self::errors`] alongside whatever succeeded in the descriptor vectors. A
/// caller can therefore spawn the valid results and report the errors, or
/// reject the whole import when `errors` is non-empty.
#[derive(Debug, Default)]
pub struct GltfImportResult {
    /// Imported model descriptors, including mesh data, materials, skins,
    /// skeletons, and instance transforms.
    pub models: Vec<ModelDescriptor>,
    /// Imported camera descriptors.
    pub cameras: Vec<CameraDescriptor>,
    /// Imported punctual light descriptors.
    pub lights: Vec<LightDescriptor>,
    /// Imported animation clips shared by reference.
    pub animations: Vec<Arc<AnimationClip>>,
    /// Opt-in colliders, filled by [`GltfImportResult::generate_colliders`].
    pub colliders: Vec<ImportedCollider3D>,
    /// Non-fatal errors collected while importing individual objects.
    ///
    /// An empty vector means the import fully succeeded.
    pub errors: Vec<Box<dyn Error>>,
}

impl GltfImportResult {
    /// Creates an empty result with no descriptors, colliders, or errors.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Moves every descriptor, collider, and error from `other` into `self`.
    ///
    /// Used to merge the results of multiple targeted imports into one result.
    pub fn extend(&mut self, other: Self) {
        self.models.extend(other.models);
        self.cameras.extend(other.cameras);
        self.lights.extend(other.lights);
        self.animations.extend(other.animations);
        self.colliders.extend(other.colliders);
        self.errors.extend(other.errors);
    }

    /// Composes root-space placements under every imported model instance.
    ///
    /// Each placement produces a copy of every existing instance, so a scene
    /// that lists the same asset twice decodes it once and renders it at both
    /// placements. An empty `placements` list leaves the imported transforms
    /// untouched.
    pub fn apply_placements(&mut self, placements: &[Transform]) {
        if placements.is_empty() {
            return;
        }

        for model in &mut self.models {
            if model.transforms.is_empty() {
                continue;
            }

            let originals = model.transforms.values().copied().collect::<Vec<_>>();
            let mut transformed = hashbrown::HashMap::new();
            for placement in placements {
                let placement_matrix = placement.to_matrix();
                for transform in &originals {
                    transformed.insert(
                        ulid::Ulid::generate(),
                        Transform::from_matrix(placement_matrix * transform.to_matrix()),
                    );
                }
            }
            model.transforms = transformed;
        }
    }

    /// Derives an AABB cuboid for every model instance.
    ///
    /// Call this explicitly to opt in. A production importer can replace the
    /// AABB with a convex hull from the same vertex data; the result type stays
    /// the same. Models that share a mesh but use several instances each get
    /// their own collider.
    pub fn generate_colliders(&mut self) {
        self.colliders.clear();

        for model in &self.models {
            let Some((min, max)) = mesh_bounds(&model.mesh.vertices) else {
                continue;
            };
            let local_half = (max - min) * 0.5;
            let local_center = (max + min) * 0.5;

            for (index, transform) in model.transforms.values().enumerate() {
                let scaled_half = cgmath::Vector3::new(
                    local_half.x * transform.scale.x.abs(),
                    local_half.y * transform.scale.y.abs(),
                    local_half.z * transform.scale.z.abs(),
                );
                let center = transform.position + transform.rotation * local_center;

                self.colliders.push(ImportedCollider3D {
                    label: format!("{} Collider {index}", model.label),
                    half_extents: [scaled_half.x, scaled_half.y, scaled_half.z],
                    position: [center.x, center.y, center.z],
                    rotation: [
                        transform.rotation.s,
                        transform.rotation.v.x,
                        transform.rotation.v.y,
                        transform.rotation.v.z,
                    ],
                });
            }
        }
    }
}

fn mesh_bounds(
    vertices: &[ignit_vertex::Vertex],
) -> Option<(cgmath::Vector3<f32>, cgmath::Vector3<f32>)> {
    let first = vertices.first()?.position;
    let mut min = first;
    let mut max = first;

    for vertex in &vertices[1..] {
        min.x = min.x.min(vertex.position.x);
        min.y = min.y.min(vertex.position.y);
        min.z = min.z.min(vertex.position.z);
        max.x = max.x.max(vertex.position.x);
        max.y = max.y.max(vertex.position.y);
        max.z = max.z.max(vertex.position.z);
    }

    Some((min, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{Quaternion, Vector2, Vector3};
    use ignit_math::Transform;
    use ignit_mesh::MeshDescriptor;
    use ignit_vertex::Vertex;

    fn model_with_bounds() -> ModelDescriptor {
        let vertices = vec![
            Vertex {
                position: Vector3::new(-1.0, 0.0, -2.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 0.0, 1.0),
                uv: Vector2::new(0.0, 0.0),
            },
            Vertex {
                position: Vector3::new(1.0, 2.0, 2.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                tangent: Vector3::new(1.0, 0.0, 0.0),
                bitangent: Vector3::new(0.0, 0.0, 1.0),
                uv: Vector2::new(1.0, 1.0),
            },
        ];
        let mut model = ModelDescriptor {
            label: "Test".into(),
            mesh: Arc::new(MeshDescriptor::new(vertices, vec![0, 1, 0])),
            materials: Vec::new(),
            transforms: Default::default(),
            skin: None,
            skeleton: None,
        };
        model.transforms.insert(
            ulid::Ulid::generate(),
            Transform::new(
                Vector3::new(10.0, 0.0, 0.0),
                Quaternion::new(1.0, 0.0, 0.0, 0.0),
                Vector3::new(1.0, 1.0, 1.0),
            ),
        );
        model
    }

    #[test]
    fn placements_duplicate_and_compose_model_instances() {
        let mut result = GltfImportResult {
            models: vec![model_with_bounds()],
            ..Default::default()
        };

        result.apply_placements(&[
            Transform::new(
                Vector3::new(0.0, 1.0, 0.0),
                Quaternion::new(1.0, 0.0, 0.0, 0.0),
                Vector3::new(1.0, 1.0, 1.0),
            ),
            Transform::new(
                Vector3::new(0.0, 2.0, 0.0),
                Quaternion::new(1.0, 0.0, 0.0, 0.0),
                Vector3::new(2.0, 2.0, 2.0),
            ),
        ]);

        let mut positions = result.models[0]
            .transforms
            .values()
            .map(|transform| transform.position)
            .collect::<Vec<_>>();
        positions.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());

        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0], Vector3::new(10.0, 1.0, 0.0));
        assert_eq!(positions[1], Vector3::new(20.0, 2.0, 0.0));
    }

    #[test]
    fn empty_placements_leave_imported_transforms_untouched() {
        let mut result = GltfImportResult {
            models: vec![model_with_bounds()],
            ..Default::default()
        };
        let before = result.models[0].transforms.clone();

        result.apply_placements(&[]);

        assert_eq!(result.models[0].transforms, before);
    }

    #[test]
    fn colliders_use_mesh_bounds_and_instance_transform() {
        let mut result = GltfImportResult {
            models: vec![model_with_bounds()],
            ..Default::default()
        };
        result.generate_colliders();

        assert_eq!(result.colliders.len(), 1);
        let collider = &result.colliders[0];
        assert_eq!(collider.half_extents, [1.0, 1.0, 2.0]);
        assert_eq!(collider.position, [10.0, 1.0, 0.0]);
    }

    #[test]
    fn models_without_vertices_are_skipped() {
        let mut result = GltfImportResult::default();
        result.generate_colliders();
        assert!(result.colliders.is_empty());
    }
}
