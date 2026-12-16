use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::Arc,
};

use hashbrown::HashMap;
use ulid::Ulid;

use ignit_animation::{SkeletonDescriptor, SkinData};
use ignit_material_shader::MaterialShaderDescriptor;
use ignit_math::{Mode, Transform};

use ignit_mesh::MeshDescriptor;

/// Descriptor for a model.
#[derive(Debug, Clone)]
pub struct ModelDescriptor {
    /// Human-readable model name used in diagnostics and editors.
    pub label: String,
    /// Shared CPU mesh data used to create and cache the GPU mesh.
    pub mesh: Arc<MeshDescriptor>,
    /// Multiple -> Multiple materials being rendered on-top
    /// Only define multiple if really required, e.g. "wireframes on-top of solid"
    pub materials: Vec<Arc<MaterialShaderDescriptor>>,
    /// Multiple -> Multiple instances of the same model
    pub transforms: HashMap<Ulid, Transform>,
    /// Per-vertex joint indices and weights for CPU skinning.
    pub skin: Option<Arc<SkinData>>,
    /// Rest-pose skeleton used by the animation system.
    pub skeleton: Option<Arc<SkeletonDescriptor>>,
}

impl ModelDescriptor {
    /// Sets one or multiple [`Transform`]s for this [`ModelDescriptor`].
    /// Will **replace** _any_ [`Transform`]s with the given [`Transform`]s.
    ///
    /// If this [`ModelDescriptor`] has multiple transform instances defined,
    /// all will be effectively removed with this.
    pub fn set_transforms(&mut self, transforms: HashMap<Ulid, Transform>) {
        self.transforms = transforms;
    }

    /// Sets a specific [`Transform`] on this [`ModelDescriptor`].
    /// Will **replace** the selected [`Transform`] with the given
    /// [`Transform`], if found.
    pub fn set_specific_transform(&mut self, transform: Transform, ulid: Ulid) {
        if let Some(model_transform) = self.transforms.get_mut(&ulid) {
            *model_transform = transform;
        }
    }

    /// Adds a [`Transform`] to the [`ModelDescriptor`] with a new ULID.
    /// Effectively, instancing the model.
    pub fn add_transform(&mut self, transform: Transform) -> Ulid {
        let ulid = Ulid::generate();
        self.transforms.insert(ulid, transform);
        ulid
    }

    /// Removes a [`Transform`] from the [`ModelDescriptor`].
    ///
    /// ⚠️ Make sure at least one [`Transform`] is present!
    pub fn remove_transform(&mut self, ulid: &Ulid) -> Option<Transform> {
        self.transforms.remove(ulid)
    }

    /// Applies the given [`Transform`] to the [`ModelDescriptor`].
    /// _All_ defined [`Transform`]s will be offset by the given
    /// [`Transform`].
    pub fn apply_transform(&mut self, mode: Mode<Transform>) {
        self.transforms.values_mut().for_each(|x| match mode {
            Mode::Overwrite(transform) => *x = transform,
            Mode::Offset(transform)
            | Mode::OffsetViewAligned(transform)
            | Mode::OffsetViewAlignedWithY(transform) => x.apply_transform(transform),
        });
    }

    /// Applies the given [`Transform`] to the [`ModelDescriptor`] given a
    /// specific ULID for the [`Transform`] selection.
    /// _Only_ the defined [`Transform`] will be offset by the given
    /// [`Transform`].
    pub fn apply_transform_specific(&mut self, mode: Mode<Transform>, ulid: &Ulid) {
        if let Some(model_transform) = self.transforms.get_mut(ulid) {
            match mode {
                Mode::Overwrite(transform) => *model_transform = transform,
                Mode::Offset(transform)
                | Mode::OffsetViewAligned(transform)
                | Mode::OffsetViewAlignedWithY(transform) => {
                    model_transform.apply_transform(transform)
                }
            }
        }
    }

    /// Computes a hash for instance detection based on mesh and materials.
    pub fn instance_hash(&self) -> Ulid {
        let mut hasher = DefaultHasher::new();

        // Hash mesh vertices and indices
        self.mesh.vertices.hash(&mut hasher);
        self.mesh.indices.hash(&mut hasher);
        self.skin.hash(&mut hasher);

        // Hash materials
        for material in &self.materials {
            material.hash(&mut hasher);
        }

        let hash_u64 = hasher.finish();
        // Convert u64 hash to Ulid by using it as the lower 64 bits
        // and setting timestamp to 0 (deterministic for same inputs)
        let bytes = [
            0,
            0,
            0,
            0,
            0,
            0, // timestamp (6 bytes, set to 0)
            (hash_u64 >> 56) as u8,
            (hash_u64 >> 48) as u8,
            (hash_u64 >> 40) as u8,
            (hash_u64 >> 32) as u8,
            (hash_u64 >> 24) as u8,
            (hash_u64 >> 16) as u8,
            (hash_u64 >> 8) as u8,
            hash_u64 as u8,
            0,
            0, // randomness (2 bytes, set to 0)
        ];
        Ulid::from_bytes(bytes)
    }
}
