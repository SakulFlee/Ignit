mod audio;
mod material;
pub use audio::*;
pub use material::*;

mod format;
#[allow(unused_imports)]
pub use format::*;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cgmath::{Quaternion, Vector3};
use ignit_material_shader::MaterialShaderDescriptor;
use ignit_math::Transform;
use ignit_mesh::MeshDescriptor;
use ignit_serialization::DocumentFormat;

use crate::shapes;

/// One procedural entity in a scene document.
///
/// The entity combines a generated [`SceneShape`] with a named material from
/// [`SceneBuilder::materials`], a local transform, and an optional
/// [`ScenePhysics`] declaration. Applying [`SceneBuilder::build`] turns each
/// entity into the mesh, material descriptor, and transform tuple the runtime
/// spawns.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Entity")]
pub struct EntityDescriptor {
    /// Stable editor identity. Assigned on first editor save when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name shown in editor outliners and debug views.
    pub label: Option<String>,
    /// Procedural mesh shape and its generator parameters.
    pub shape: SceneShape,
    /// Key into [`SceneBuilder::materials`] selecting this entity's material.
    ///
    /// Missing keys fall back to a neutral grey colour material at build time.
    pub material: String,
    /// Local transform relative to the scene origin.
    pub transform: TransformDef,
    /// Optional sparse PBR material override applied on top of the selected
    /// material in [`SceneBuilder::materials`].
    ///
    /// Stored per entity so procedural shapes can be inspected and textured in
    /// the model preview without editing the shared material table. Omitted
    /// when absent so existing scene documents parse and round-trip unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_override: Option<ignit_shader_pbr::PbrMaterialOverride>,
    /// Optional physics body/collider declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physics: Option<ScenePhysics>,
}

/// How a procedural scene entity participates in physics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SceneMotion {
    /// Fixed level geometry.
    #[default]
    Static,
    /// Simulated by forces and contacts.
    Dynamic,
    /// Driven by gameplay targets.
    Kinematic,
}

/// A collider description in the procedural scene format.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum SceneCollider {
    /// Use the entity's mesh bounds (a cuboid AABB).
    #[default]
    Auto,
    /// Explicit box half extents in metres.
    Cuboid {
        /// Half extents along the local X, Y, and Z axes in metres.
        half_extents: [f32; 3],
    },
    /// Sphere in metres.
    Ball {
        /// Sphere radius in metres.
        radius: f32,
    },
    /// Capsule aligned with +Y.
    Capsule {
        /// Half height of the cylindrical section in metres.
        half_height: f32,
        /// Capsule radius in metres.
        radius: f32,
    },
}

/// Physics settings attached to a procedural scene entity.
///
/// The declaration is backend-neutral: games map these fields onto the active
/// physics backend when spawning an entity. Defaults produce fixed geometry
/// with an automatic AABB collider and default friction.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScenePhysics {
    /// Whether the body is static, dynamic, or kinematic.
    #[serde(default)]
    pub motion: SceneMotion,
    /// Collider shape used for this entity.
    #[serde(default)]
    pub collider: SceneCollider,
    /// Sensors report overlaps but do not resolve contacts.
    #[serde(default)]
    pub sensor: bool,
    /// Surface friction coefficient. Defaults to `0.5`.
    #[serde(default = "default_friction")]
    pub friction: f32,
    /// Bounciness in `0..=1`. Defaults to `0.0` (no bounce).
    #[serde(default)]
    pub restitution: f32,
    /// Mass density in kilograms per cubic metre. Defaults to `1.0`.
    #[serde(default = "default_density")]
    pub density: f32,
    /// Multiplier for world gravity. `0.0` disables gravity for this body.
    #[serde(default = "default_gravity_scale")]
    pub gravity_scale: f32,
    /// Linear velocity damping per second. Defaults to `0.0`.
    #[serde(default)]
    pub linear_damping: f32,
    /// Angular velocity damping per second. Defaults to `0.0`.
    #[serde(default)]
    pub angular_damping: f32,
    /// Collision membership bitmask. Defaults to all layers.
    #[serde(default = "default_collision_mask")]
    pub collision_memberships: u32,
    /// Collision filter bitmask. Defaults to all layers.
    #[serde(default = "default_collision_mask")]
    pub collision_filters: u32,
    /// Opts into contact-force events above this threshold in newtons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_force_threshold: Option<f32>,
}

fn default_friction() -> f32 {
    0.5
}

fn default_density() -> f32 {
    1.0
}

fn default_gravity_scale() -> f32 {
    1.0
}

fn default_collision_mask() -> u32 {
    u32::MAX
}

impl Default for ScenePhysics {
    fn default() -> Self {
        Self {
            motion: SceneMotion::Static,
            collider: SceneCollider::Auto,
            sensor: false,
            friction: default_friction(),
            restitution: 0.0,
            density: default_density(),
            gravity_scale: default_gravity_scale(),
            linear_damping: 0.0,
            angular_damping: 0.0,
            collision_memberships: default_collision_mask(),
            collision_filters: default_collision_mask(),
            contact_force_threshold: None,
        }
    }
}

/// Light kinds supported by the procedural scene format.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SceneLightKind {
    /// Omnidirectional point light at `position`.
    #[default]
    Point,
    /// Parallel light shining along `direction` from infinitely far away.
    Directional,
    /// Cone-shaped light at `position` aimed along `direction`.
    Spot,
}

/// First-class light stored next to scene geometry.
///
/// Fields are serialized with `#[serde(default)]`, so older documents that omit
/// a field pick up the values from [`SceneLight::default`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneLight {
    /// Stable editor identity, if assigned.
    pub id: Option<String>,
    /// Optional display name used by editor outliners.
    pub label: Option<String>,
    /// Point, directional, or spot light behavior.
    pub kind: SceneLightKind,
    /// Linear RGB colour of the emitted light.
    pub color: [f32; 3],
    /// Emitted intensity in arbitrary engine units.
    pub intensity: f32,
    /// World-space position for point and spot lights.
    pub position: [f32; 3],
    /// Normalized direction the light points along. Used by directional and
    /// spot lights; defaults to straight down (`-Y`).
    pub direction: [f32; 3],
    /// Maximum influence distance for point and spot lights.
    pub range: f32,
    /// Inner cone half-angle in radians for spot lights.
    pub inner_cone_angle: f32,
    /// Outer cone half-angle in radians for spot lights.
    pub outer_cone_angle: f32,
}

impl Default for SceneLight {
    fn default() -> Self {
        Self {
            id: None,
            label: Some("Light".to_string()),
            kind: SceneLightKind::Point,
            color: [1.0, 1.0, 1.0],
            intensity: 1.0,
            position: [0.0, 3.0, 0.0],
            direction: [0.0, -1.0, 0.0],
            range: 20.0,
            inner_cone_angle: 0.35,
            outer_cone_angle: 0.6,
        }
    }
}

/// First-class scene camera.
///
/// Position and rotation are stored as plain arrays so the camera can be
/// serialized directly and copied into an `ignit_camera::CameraDescriptor`
/// or entity transform when the scene is spawned.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneCamera {
    /// Stable editor identity, if assigned.
    pub id: Option<String>,
    /// Optional display name used by editor outliners.
    pub label: Option<String>,
    /// World-space camera position.
    pub position: [f32; 3],
    /// Orientation quaternion as `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Vertical field of view in degrees.
    pub fovy_degrees: f32,
    /// Near clip distance in metres.
    pub near: f32,
    /// Far clip distance in metres.
    pub far: f32,
}

impl Default for SceneCamera {
    fn default() -> Self {
        Self {
            id: None,
            label: Some("Scene camera".to_string()),
            position: [0.0, 2.0, 6.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            fovy_degrees: 45.0,
            near: 0.1,
            far: 500.0,
        }
    }
}

/// Environment settings captured with the scene document.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneEnvironment {
    /// Optional sky asset path; `None` means the runtime's default sky.
    pub sky: Option<String>,
    /// Ambient light colour as linear RGB.
    pub ambient: [f32; 3],
    /// Ambient light strength multiplier.
    pub intensity: f32,
    /// Tonemapping exposure multiplier.
    pub exposure: f32,
}

impl Default for SceneEnvironment {
    fn default() -> Self {
        Self {
            sky: None,
            ambient: [0.3, 0.32, 0.38],
            intensity: 1.0,
            exposure: 1.0,
        }
    }
}

/// Serializable transform stored in scene documents.
///
/// This mirrors [`ignit_math::Transform`] using fixed-size arrays so it can be
/// written to RON/JSON/TOML/YAML directly and converted with `From`/`Into`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Transform")]
pub struct TransformDef {
    /// Translation in metres as `[x, y, z]`.
    pub position: [f32; 3],
    /// Rotation quaternion as `[w, x, y, z]`; identity is `[1, 0, 0, 0]`.
    pub rotation: [f32; 4],
    /// Non-uniform scale as `[x, y, z]`; identity is `[1, 1, 1]`.
    pub scale: [f32; 3],
}

impl TransformDef {
    /// Whether this transform is the identity (no translation, rotation, or
    /// scaling).
    pub fn is_identity(&self) -> bool {
        self.position == [0.0; 3]
            && self.rotation == [1.0, 0.0, 0.0, 0.0]
            && self.scale == [1.0, 1.0, 1.0]
    }
}

impl Default for TransformDef {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [1.0, 0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

impl From<TransformDef> for Transform {
    fn from(t: TransformDef) -> Self {
        Transform {
            position: Vector3::new(t.position[0], t.position[1], t.position[2]),
            rotation: Quaternion::new(t.rotation[0], t.rotation[1], t.rotation[2], t.rotation[3]),
            scale: Vector3::new(t.scale[0], t.scale[1], t.scale[2]),
        }
    }
}

fn compose_transform_defs(parent: &TransformDef, child: &TransformDef) -> TransformDef {
    if parent.is_identity() {
        return child.clone();
    }
    if child.is_identity() {
        return parent.clone();
    }
    let parent: Transform = parent.clone().into();
    let child: Transform = child.clone().into();
    Transform::from_matrix(parent.to_matrix() * child.to_matrix()).into()
}

impl From<Transform> for TransformDef {
    fn from(t: Transform) -> Self {
        Self {
            position: [t.position.x, t.position.y, t.position.z],
            rotation: [t.rotation.s, t.rotation.v.x, t.rotation.v.y, t.rotation.v.z],
            scale: [t.scale.x, t.scale.y, t.scale.z],
        }
    }
}

/// Sparse PBR material override for one imported model part and material slot.
///
/// The importer creates one model descriptor per glTF primitive. `part` indexes
/// those descriptors in import order and `slot` indexes the part's material
/// list. Untouched channels stay inherited from the imported glTF material, so
/// overrides are saved directly in scene documents without rewriting the source
/// glTF file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneModelMaterialOverride {
    /// Imported part index in the glTF result.
    pub part: u32,
    /// Material slot inside that imported part.
    pub slot: u32,
    /// Sparse per-channel PBR override.
    pub material: ignit_shader_pbr::PbrMaterialOverride,
}

/// A glTF asset imported into the scene.
///
/// `path` is relative to the asset root managed by the file manager, so a
/// model normally lives at `Models/<name>.glb`. `transform` is composed under
/// the asset's own node transforms, which keeps authored node offsets intact
/// while still placing the model in the scene.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Model")]
pub struct SceneModel {
    /// Stable editor identity. Assigned on first editor save when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name shown in editor outliners and debug views.
    pub label: Option<String>,
    /// Asset path relative to the file-manager root, typically `Models/<name>.glb`.
    pub path: String,
    /// Scene-space placement composed under the glTF file's node transforms.
    pub transform: TransformDef,
    /// Non-destructive corrections applied to the imported glTF asset before
    /// the scene placement transform. The effective model placement is
    /// `transform * import_adjustments`.
    #[serde(default, skip_serializing_if = "TransformDef::is_identity")]
    pub import_adjustments: TransformDef,
    /// Per-part material replacements authored in the model preview.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_overrides: Vec<SceneModelMaterialOverride>,
}

impl SceneModel {
    /// Returns the effective placement transform after composing the scene
    /// placement with the import adjustments.
    ///
    /// Returns the stored transforms directly when either side is the
    /// identity so existing scenes keep exact negative scales and avoid matrix
    /// decomposition noise.
    pub fn effective_transform(&self) -> TransformDef {
        if self.import_adjustments.is_identity() {
            return self.transform.clone();
        }
        if self.transform.is_identity() {
            return self.import_adjustments.clone();
        }
        let scene: Transform = self.transform.clone().into();
        let adjustments: Transform = self.import_adjustments.clone().into();
        Transform::from_matrix(scene.to_matrix() * adjustments.to_matrix()).into()
    }
}

/// One glTF file and the placements it should be instanced at.
///
/// Produced by [`SceneBuilder::model_imports`] so references to the same asset
/// are decoded once and then instanced at each placement. Models with
/// different material overrides use separate imports so each placement keeps
/// its authored material edits.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneModelImport {
    /// Asset path shared by all placements.
    pub path: String,
    /// Scene-space transforms for every referenced instance of the asset.
    pub placements: Vec<Transform>,
    /// Sparse material overrides applied after import.
    pub material_overrides: Vec<SceneModelMaterialOverride>,
}

/// Procedural mesh shape stored on a scene entity.
///
/// The variant name matches the RON representation (for example `Cube` for
/// [`SceneShape::Box`]). Use [`SceneShape::generate`] or
/// [`SceneBuilder::build`] to turn the parameters into a mesh.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SceneShape {
    /// Flat plane in the XZ plane facing +Y.
    Plane {
        /// Full extent along X and Z in metres.
        size: [f32; 2],
        /// Number of grid cells per axis (minimum 1).
        subdivisions: u32,
    },
    /// Axis-aligned box centred at the entity origin.
    #[serde(rename = "Cube")]
    Box {
        /// Full extent along X, Y, and Z in metres.
        size: [f32; 3],
    },
    /// Latitude/longitude sphere.
    UvSphere {
        /// Sphere radius in metres.
        radius: f32,
        /// Longitude division count (minimum 3).
        segments: u32,
        /// Latitude division count (minimum 2).
        rings: u32,
    },
    /// Geodesic sphere built by subdividing an icosahedron.
    Icosphere {
        /// Sphere radius in metres.
        radius: f32,
        /// Number of recursive subdivision passes.
        subdivisions: u32,
    },
    /// Capped cylinder aligned with the Y axis.
    Cylinder {
        /// Side radius in metres.
        radius: f32,
        /// Full height in metres.
        height: f32,
        /// Radial division count (minimum 3).
        segments: u32,
    },
    /// Cone with its apex along +Y and a closed bottom cap.
    Cone {
        /// Base radius in metres.
        radius: f32,
        /// Full apex-to-base height in metres.
        height: f32,
        /// Radial division count (minimum 3).
        segments: u32,
    },
    /// Torus centred at the origin around the Y axis.
    Torus {
        /// Distance from the origin to the tube centreline in metres.
        major_radius: f32,
        /// Tube radius in metres.
        minor_radius: f32,
        /// Ring count around the major circle (minimum 3).
        major_segments: u32,
        /// Ring count around the minor circle (minimum 3).
        minor_segments: u32,
    },
    /// Capsule aligned with the Y axis with hemispherical ends.
    Capsule {
        /// Hemisphere radius in metres.
        radius: f32,
        /// Height of the cylindrical body between the hemispheres in metres.
        height: f32,
        /// Radial division count (minimum 3).
        segments: u32,
        /// Total vertical division count split across hemispheres and body
        /// (minimum 4).
        rings: u32,
    },
    /// Flat disk in the XZ plane facing +Y.
    Disk {
        /// Disk radius in metres.
        radius: f32,
        /// Number of radial divisions (minimum 3).
        segments: u32,
    },
    /// Procedural heightfield terrain centred on the origin.
    Terrain {
        /// Full extent along X in metres.
        width: f32,
        /// Full extent along Z in metres.
        depth: f32,
        /// Total vertical relief in metres.
        height: f32,
        /// Grid cell count per axis (minimum 2).
        subdivisions: u32,
        /// Deterministic height-noise seed.
        seed: u32,
    },
    /// Flat subdivided grid in the XZ plane facing +Y.
    Grid {
        /// Full extent along X in metres.
        width: f32,
        /// Full extent along Z in metres.
        depth: f32,
        /// Requested column count; the generator uses `cols.max(rows)` cells
        /// per axis.
        cols: u32,
        /// Requested row count; the generator uses `cols.max(rows)` cells per
        /// axis.
        rows: u32,
    },
}

impl SceneShape {
    /// Generates the mesh for this shape's stored parameters.
    ///
    /// Delegates to the matching function in [`crate::shapes`] and returns a
    /// new [`MeshDescriptor`] each call.
    pub fn generate(&self) -> MeshDescriptor {
        match *self {
            SceneShape::Plane { size, subdivisions } => {
                shapes::plane(cgmath::Vector2::new(size[0], size[1]), subdivisions)
            }
            SceneShape::Box { size } => {
                shapes::box_(cgmath::Vector3::new(size[0], size[1], size[2]))
            }
            SceneShape::UvSphere {
                radius,
                segments,
                rings,
            } => shapes::uv_sphere(radius, segments, rings),
            SceneShape::Icosphere {
                radius,
                subdivisions,
            } => shapes::icosphere(radius, subdivisions),
            SceneShape::Cylinder {
                radius,
                height,
                segments,
            } => shapes::cylinder(radius, height, segments),
            SceneShape::Cone {
                radius,
                height,
                segments,
            } => shapes::cone(radius, height, segments),
            SceneShape::Torus {
                major_radius,
                minor_radius,
                major_segments,
                minor_segments,
            } => shapes::torus(major_radius, minor_radius, major_segments, minor_segments),
            SceneShape::Capsule {
                radius,
                height,
                segments,
                rings,
            } => shapes::capsule(radius, height, segments, rings),
            SceneShape::Disk { radius, segments } => shapes::disk(radius, segments),
            SceneShape::Terrain {
                width,
                depth,
                height,
                subdivisions,
                seed,
            } => shapes::terrain(width, depth, height, subdivisions, seed),
            SceneShape::Grid {
                width,
                depth,
                cols,
                rows,
            } => shapes::grid(width, depth, cols, rows),
        }
    }
}

/// One named transform group (an empty node) in a scene document.
///
/// Groups can own child groups, entities, or models through
/// [`SceneBuilder::set_parent`]. A group's transform is applied to every
/// descendant's placement.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Group")]
pub struct SceneGroup {
    /// Stable editor identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name shown in editor outliners.
    pub label: Option<String>,
    /// Local transform relative to the group's parent, or world when unparented.
    pub transform: TransformDef,
}

/// Parent relationship between two scene nodes.
///
/// `child` and `parent` are stable scene IDs. Storing relationships separately
/// keeps older documents with no hierarchy byte-identical and avoids adding
/// parent fields to every node type.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneParent {
    /// ID of the child group, entity, or model.
    pub child: String,
    /// ID of the parent group, entity, or model.
    pub parent: String,
}

/// Serializable procedural scene document.
///
/// A scene groups generated [`EntityDescriptor`] meshes, a name-keyed material
/// table, external glTF [`SceneModel`] placements, first-class [`SceneLight`]s,
/// authorable [`SceneAudioSource`] and [`SceneAudioZone`] entries, optional
/// [`SceneGroup`] nodes, parent relationships, an optional [`SceneCamera`], and
/// optional [`SceneEnvironment`] settings.
/// Documents can be built in code, round-tripped through
/// `ignit_serialization::DocumentFormat`, or loaded from the asset root.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneBuilder {
    /// Procedural entities generated from shapes and materials.
    pub entities: Vec<EntityDescriptor>,
    /// Material table keyed by the `material` name referenced from entities.
    pub materials: HashMap<String, SceneMaterial>,
    /// External glTF assets placed in the scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<SceneModel>,
    /// Transform groups (empty nodes) that can parent other scene nodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SceneGroup>,
    /// Parent relationships between groups, entities, and models.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<SceneParent>,
    /// First-class lights stored alongside the geometry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<SceneLight>,
    /// Positional or non-spatial audio sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_sources: Vec<SceneAudioSource>,
    /// Room acoustics zones with optional entry triggers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_zones: Vec<SceneAudioZone>,
    /// Optional scene camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<SceneCamera>,
    /// Optional environment settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<SceneEnvironment>,
}

impl SceneBuilder {
    /// Creates an empty scene with no entities, materials, models, groups,
    /// parents, lights, audio, camera, or environment.
    pub fn new() -> Self {
        Self {
            entities: Vec::new(),
            materials: HashMap::new(),
            models: Vec::new(),
            groups: Vec::new(),
            parents: Vec::new(),
            lights: Vec::new(),
            audio_sources: Vec::new(),
            audio_zones: Vec::new(),
            camera: None,
            environment: None,
        }
    }

    /// Appends a transform group to the scene.
    pub fn add_group(&mut self, group: SceneGroup) -> &mut Self {
        self.groups.push(group);
        self
    }

    /// Returns whether a group, entity, or model with `id` exists.
    pub fn node_exists(&self, id: &str) -> bool {
        self.groups
            .iter()
            .any(|group| group.id.as_deref() == Some(id))
            || self
                .entities
                .iter()
                .any(|entity| entity.id.as_deref() == Some(id))
            || self
                .models
                .iter()
                .any(|model| model.id.as_deref() == Some(id))
    }

    /// Returns the parent ID of a scene node, if it has one.
    pub fn parent_of(&self, child: &str) -> Option<&str> {
        self.parents
            .iter()
            .find(|parent| parent.child == child)
            .map(|parent| parent.parent.as_str())
    }

    /// Returns the IDs of the direct children of `parent`.
    pub fn children_of(&self, parent: &str) -> Vec<&str> {
        self.parents
            .iter()
            .filter(|relationship| relationship.parent == parent)
            .map(|relationship| relationship.child.as_str())
            .collect()
    }

    /// Sets or clears the parent of `child`.
    ///
    /// Returns an error when either node is unknown, when `child` and `parent`
    /// are equal, or when the relationship would create a cycle.
    pub fn set_parent(
        &mut self,
        child: impl Into<String>,
        parent: Option<impl Into<String>>,
    ) -> Result<(), String> {
        let child = child.into();
        if !self.node_exists(&child) {
            return Err(format!("scene node '{child}' does not exist"));
        }
        self.parents
            .retain(|relationship| relationship.child != child);
        let Some(parent) = parent else {
            return Ok(());
        };
        let parent = parent.into();
        if !self.node_exists(&parent) {
            return Err(format!("scene parent '{parent}' does not exist"));
        }
        if child == parent {
            return Err(format!("scene node '{child}' cannot parent itself"));
        }
        let mut current = Some(parent.clone());
        while let Some(id) = current {
            if id == child {
                return Err(format!(
                    "parenting '{child}' under '{parent}' would create a cycle"
                ));
            }
            current = self.parent_of(&id).map(str::to_string);
        }
        self.parents.push(SceneParent { child, parent });
        Ok(())
    }

    /// Returns the stored local transform of a group, entity, or model.
    pub fn local_transform(&self, id: &str) -> Option<TransformDef> {
        if let Some(group) = self
            .groups
            .iter()
            .find(|group| group.id.as_deref() == Some(id))
        {
            return Some(group.transform.clone());
        }
        if let Some(entity) = self
            .entities
            .iter()
            .find(|entity| entity.id.as_deref() == Some(id))
        {
            return Some(entity.transform.clone());
        }
        self.models
            .iter()
            .find(|model| model.id.as_deref() == Some(id))
            .map(|model| model.effective_transform())
    }

    /// Composes a local transform with the world transform of its parent chain.
    ///
    /// Cycles or missing parents stop at the last resolvable node so editor
    /// previews remain stable while diagnostics report the invalid hierarchy.
    pub fn compose_parent_world(&self, id: Option<&str>, local: &TransformDef) -> TransformDef {
        let Some(id) = id else {
            return local.clone();
        };
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut current = self.parent_of(id).map(str::to_string);
        while let Some(node) = current {
            if !visited.insert(node.clone()) {
                break;
            }
            if let Some(transform) = self.local_transform(&node) {
                chain.push(transform);
            }
            current = self.parent_of(&node).map(str::to_string);
        }
        let mut world = local.clone();
        for parent in chain.iter().rev() {
            world = compose_transform_defs(parent, &world);
        }
        world
    }

    /// Returns the resolved world transform of a group, entity, or model.
    pub fn world_transform(&self, id: &str) -> Option<TransformDef> {
        let local = self.local_transform(id)?;
        Some(self.compose_parent_world(Some(id), &local))
    }

    /// Returns a model's effective placement composed with its parent chain.
    pub fn model_world_transform(&self, model: &SceneModel) -> TransformDef {
        let local = model.effective_transform();
        self.compose_parent_world(model.id.as_deref(), &local)
    }

    /// Validates parent references and cycles.
    ///
    /// Unknown child/parent IDs, duplicate relationships, missing IDs, and
    /// cycles are reported as errors.
    pub fn validate_hierarchy(&self) -> Result<(), String> {
        for group in &self.groups {
            if group.id.as_deref().is_none_or(str::is_empty) {
                return Err("scene group is missing an ID".to_string());
            }
        }
        let mut seen = HashSet::new();
        for relationship in &self.parents {
            if !self.node_exists(&relationship.child) {
                return Err(format!(
                    "scene parent references unknown child '{}'",
                    relationship.child
                ));
            }
            if !self.node_exists(&relationship.parent) {
                return Err(format!(
                    "scene parent references unknown parent '{}'",
                    relationship.parent
                ));
            }
            if !seen.insert(relationship.child.as_str()) {
                return Err(format!(
                    "scene node '{}' has more than one parent",
                    relationship.child
                ));
            }
            let mut visited = HashSet::new();
            let mut current = Some(relationship.child.as_str());
            while let Some(id) = current {
                if !visited.insert(id) {
                    return Err(format!("scene hierarchy has a cycle at '{id}'"));
                }
                current = self.parent_of(id);
            }
        }
        Ok(())
    }

    /// Appends an external glTF model placement to the scene.
    pub fn add_model(&mut self, model: SceneModel) -> &mut Self {
        self.models.push(model);
        self
    }

    /// Appends a first-class light to the scene.
    pub fn add_light(&mut self, light: SceneLight) -> &mut Self {
        self.lights.push(light);
        self
    }

    /// Appends an audio source to the scene.
    pub fn add_audio_source(&mut self, source: SceneAudioSource) -> &mut Self {
        self.audio_sources.push(source);
        self
    }

    /// Appends an audio zone to the scene.
    pub fn add_audio_zone(&mut self, zone: SceneAudioZone) -> &mut Self {
        self.audio_zones.push(zone);
        self
    }

    /// Sets or clears the scene camera.
    pub fn set_camera(&mut self, camera: Option<SceneCamera>) -> &mut Self {
        self.camera = camera;
        self
    }

    /// Sets or clears the environment settings.
    pub fn set_environment(&mut self, environment: Option<SceneEnvironment>) -> &mut Self {
        self.environment = environment;
        self
    }

    /// Appends a procedural entity to the scene.
    pub fn add_entity(&mut self, entity: EntityDescriptor) -> &mut Self {
        self.entities.push(entity);
        self
    }

    /// Groups the scene's glTF entries by path.
    ///
    /// Entries that reference the same file share one import and become
    /// multiple instances, so a model that appears twice is decoded once.
    pub fn model_imports(&self) -> Vec<SceneModelImport> {
        let mut imports: Vec<SceneModelImport> = Vec::new();

        for model in &self.models {
            let placement = Transform::from(model.effective_transform());
            if let Some(existing) = imports.iter_mut().find(|entry| {
                entry.path == model.path && entry.material_overrides == model.material_overrides
            }) {
                existing.placements.push(placement);
            } else {
                imports.push(SceneModelImport {
                    path: model.path.clone(),
                    placements: vec![placement],
                    material_overrides: model.material_overrides.clone(),
                });
            }
        }

        imports
    }

    /// Inserts or replaces a named material in the scene's material table.
    pub fn add_material(&mut self, name: &str, material: SceneMaterial) -> &mut Self {
        self.materials.insert(name.to_string(), material);
        self
    }

    /// Resolves one entity's material into a GPU shader descriptor.
    ///
    /// The scene material table provides the baseline material (falling back
    /// to neutral grey for missing names), then the entity's sparse
    /// `material_override` patches individual PBR channels.
    pub fn entity_material_shader(
        &self,
        entity: &EntityDescriptor,
    ) -> Arc<MaterialShaderDescriptor> {
        let material =
            self.materials
                .get(&entity.material)
                .cloned()
                .unwrap_or(SceneMaterial::Color {
                    albedo: [0.5, 0.5, 0.5, 1.0],
                    metallic: 0.0,
                    roughness: 0.5,
                });
        let base = material.into_material_shader();
        match &entity.material_override {
            Some(override_) if !override_.is_empty() => Arc::new(
                ignit_shader_pbr::apply_pbr_material_override(base.as_ref(), override_),
            ),
            _ => base,
        }
    }

    /// Generates meshes and material descriptors for every procedural entity.
    ///
    /// Returns one `(mesh, material descriptor, transform)` tuple per entity in
    /// `entities` order. Entities referencing an unknown material name receive
    /// a neutral grey colour material. External [`SceneModel`] entries, lights,
    /// camera, and environment are not included; those are consumed separately
    /// by the runtime.
    pub fn build(&self) -> Vec<(MeshDescriptor, Arc<MaterialShaderDescriptor>, Transform)> {
        let mut result = Vec::new();

        for entity in &self.entities {
            let mesh = entity.shape.generate();
            let mat_desc = self.entity_material_shader(entity);
            let transform = Transform::from(entity.transform.clone());

            result.push((mesh, mat_desc, transform));
        }

        result
    }

    /// Serializes the scene into the given document format.
    ///
    /// # Example
    ///
    /// ```
    /// use ignit_procgeo::scene::SceneBuilder;
    /// use ignit_serialization::DocumentFormat;
    ///
    /// let scene = SceneBuilder::new();
    /// let source = scene.to_source(DocumentFormat::Json).unwrap();
    /// let parsed = SceneBuilder::from_source(&source, DocumentFormat::Json).unwrap();
    /// assert!(parsed.entities.is_empty());
    /// ```
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        format.serialize(self)
    }

    /// Parses a scene document from the given format.
    pub fn from_source(input: &str, format: DocumentFormat) -> Result<Self, String> {
        format.parse(input)
    }

    /// Serializes the scene as pretty-printed RON.
    pub fn to_ron(&self) -> Result<String, ron::Error> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
    }

    /// Parses a RON scene document.
    pub fn from_ron(input: &str) -> Result<Self, ron::error::SpannedError> {
        ron::from_str(input)
    }

    /// Serializes the scene and writes it to an asset path through the global
    /// file manager.
    ///
    /// The document format is chosen from the path extension, falling back to
    /// RON for unknown extensions.
    pub fn save(&self, path: &str) -> Result<(), Box<dyn std::error::Error>> {
        let s = self
            .to_source(DocumentFormat::from_path(path))
            .map_err(|error| {
                Box::new(std::io::Error::other(error)) as Box<dyn std::error::Error>
            })?;
        let file_manager = ignit_file_manager::FileManager::global()
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
        file_manager
            .write_bytes(path, s.as_bytes())
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
        Ok(())
    }

    /// Reads and parses a scene document from an asset path through the global
    /// file manager.
    ///
    /// The document format is chosen from the path extension, falling back to
    /// RON for unknown extensions.
    pub fn load(path: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let file_manager = ignit_file_manager::FileManager::global()
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
        let s = file_manager
            .read_asset_to_string(path)
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
        let scene = Self::from_source(&s, DocumentFormat::from_path(path)).map_err(|error| {
            Box::new(std::io::Error::other(error)) as Box<dyn std::error::Error>
        })?;
        Ok(scene)
    }
}

impl Default for SceneBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_round_trip() {
        let input = r#"
SceneBuilder(
    entities: [
        Entity(
            label: Some("Cube"),
            shape: Cube(size: (1.0, 1.0, 1.0)),
            material: "red",
            transform: Transform(position: (0.0, 0.0, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
        ),
    ],
    materials: {
        "red": Color(albedo: (1.0, 0.0, 0.0, 1.0), metallic: 0.0, roughness: 0.5),
    },
)
"#;
        let scene = SceneBuilder::from_ron(input).expect("Failed to parse RON");
        assert_eq!(scene.entities.len(), 1);
        assert_eq!(scene.materials.len(), 1);
        assert_eq!(scene.entities[0].label.as_deref(), Some("Cube"));

        let mesh = scene.entities[0].shape.generate();
        assert!(!mesh.vertices.is_empty());
        assert!(!mesh.indices.is_empty());
    }

    #[test]
    fn scene_models_parse_and_group_by_path() {
        let input = r#"
SceneBuilder(
    entities: [],
    materials: {},
    models: [
        Model(
            label: Some("Helmet R2"),
            path: "Models/DamagedHelmet.glb",
            transform: Transform(position: (10.0, 2.2, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
        ),
        Model(
            label: Some("Helmet R5"),
            path: "Models/DamagedHelmet.glb",
            transform: Transform(position: (20.0, 2.2, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
        ),
        Model(
            label: Some("Fox"),
            path: "Models/Fox.glb",
            transform: Transform(position: (7.0, 0.0, 20.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (0.03, 0.03, 0.03)),
        ),
    ],
)
"#;
        let scene = SceneBuilder::from_ron(input).expect("model scene must parse");
        assert_eq!(scene.models.len(), 3);

        let imports = scene.model_imports();
        assert_eq!(imports.len(), 2);

        let helmets = imports
            .iter()
            .find(|import| import.path == "Models/DamagedHelmet.glb")
            .expect("helmet import");
        assert_eq!(helmets.placements.len(), 2);
        assert_eq!(helmets.placements[0].position, Vector3::new(10.0, 2.2, 0.0));
        assert_eq!(helmets.placements[1].position, Vector3::new(20.0, 2.2, 0.0));

        let fox = imports
            .iter()
            .find(|import| import.path == "Models/Fox.glb")
            .expect("fox import");
        assert_eq!(fox.placements[0].scale, Vector3::new(0.03, 0.03, 0.03));
    }

    #[test]
    fn entity_material_override_patches_scene_material() {
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "red",
            SceneMaterial::Color {
                albedo: [1.0, 0.0, 0.0, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: Some("cube".into()),
            label: Some("Cube".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "red".into(),
            transform: TransformDef::default(),
            material_override: None,
        });
        let base = ignit_shader_pbr::inspect_pbr_material(
            scene.entity_material_shader(&scene.entities[0]).as_ref(),
        )
        .expect("base PBR material");
        assert!(base.base_color[0] > 0.9 && base.base_color[2] < 0.01);

        scene.entities[0].material_override = Some(ignit_shader_pbr::PbrMaterialOverride {
            base_color: Some(ignit_shader_pbr::PbrColorChannelOverride {
                mode: ignit_shader_pbr::PbrChannelMode::Value,
                value: [0.0, 0.0, 1.0, 1.0],
                texture: None,
            }),
            ..Default::default()
        });
        let patched = ignit_shader_pbr::inspect_pbr_material(
            scene.entity_material_shader(&scene.entities[0]).as_ref(),
        )
        .expect("patched PBR material");
        assert!(patched.base_color[2] > 0.9 && patched.base_color[0] < 0.01);

        let built = scene.build();
        let built_snapshot =
            ignit_shader_pbr::inspect_pbr_material(&built[0].1).expect("built PBR material");
        assert!(built_snapshot.base_color[2] > 0.9);

        let source = scene.to_ron().unwrap();
        assert!(source.contains("material_override"));
        let mut parsed = SceneBuilder::from_ron(&source).unwrap();
        assert!(parsed.entities[0].material_override.is_some());

        parsed.entities[0].material_override = None;
        assert!(!parsed.to_ron().unwrap().contains("material_override"));
    }

    #[test]
    fn model_import_adjustments_compose_with_scene_placement() {
        let input = r#"
SceneBuilder(
    entities: [],
    materials: {},
    models: [
        Model(
            label: Some("Adjusted"),
            path: "Models/Adjusted.glb",
            transform: Transform(position: (10.0, 0.0, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (2.0, 2.0, 2.0)),
            import_adjustments: Transform(position: (1.0, 0.0, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (0.5, 0.5, 0.5)),
        ),
    ],
)
"#;
        let scene = SceneBuilder::from_ron(input).expect("adjusted model scene must parse");
        let effective = scene.models[0].effective_transform();
        assert!((effective.position[0] - 12.0).abs() < 1.0e-5);
        assert!((effective.scale[0] - 1.0).abs() < 1.0e-5);
        let imports = scene.model_imports();
        assert_eq!(imports.len(), 1);
        assert!((imports[0].placements[0].position.x - 12.0).abs() < 1.0e-5);
        assert!((imports[0].placements[0].scale.x - 1.0).abs() < 1.0e-5);

        let source = scene.to_ron().unwrap();
        assert!(source.contains("import_adjustments"));
        let round_trip = SceneBuilder::from_ron(&source).unwrap();
        assert_eq!(
            round_trip.models[0].import_adjustments.position,
            [1.0, 0.0, 0.0]
        );

        let legacy = SceneBuilder::from_ron(
            r#"SceneBuilder(entities: [], materials: {}, models: [Model(label: None, path: "Models/Legacy.glb", transform: Transform(position: (1.0, 2.0, 3.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, -1.0, 1.0)))])"#,
        )
        .expect("legacy model scene must parse");
        assert!(legacy.models[0].import_adjustments.is_identity());
        assert!(!legacy.to_ron().unwrap().contains("import_adjustments"));
        assert_eq!(
            legacy.models[0].effective_transform().scale,
            [1.0, -1.0, 1.0]
        );
    }

    #[test]
    fn scenes_without_models_still_parse() {
        let scene = SceneBuilder::from_ron(r#"SceneBuilder(entities: [], materials: {})"#)
            .expect("model-free scene must parse");

        assert!(scene.models.is_empty());
        assert!(scene.model_imports().is_empty());
    }

    #[test]
    fn physics_declarations_parse_and_default_off() {
        let input = r#"
SceneBuilder(
    entities: [
        Entity(
            label: Some("Crate"),
            shape: Cube(size: (1.0, 1.0, 1.0)),
            material: "red",
            transform: Transform(position: (0.0, 1.0, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
            physics: Some((
                motion: Dynamic,
                collider: Cuboid(half_extents: (0.5, 0.5, 0.5)),
                friction: 0.8,
            )),
        ),
        Entity(
            label: Some("Floor"),
            shape: Plane(size: (10.0, 10.0), subdivisions: 2),
            material: "red",
            transform: Transform(position: (0.0, 0.0, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
        ),
    ],
    materials: {
        "red": Color(albedo: (1.0, 0.0, 0.0, 1.0), metallic: 0.0, roughness: 0.5),
    },
)
"#;
        let scene = SceneBuilder::from_ron(input).expect("physics scene must parse");
        let physics = scene.entities[0].physics.as_ref().expect("physics block");
        assert_eq!(physics.motion, SceneMotion::Dynamic);
        assert_eq!(
            physics.collider,
            SceneCollider::Cuboid {
                half_extents: [0.5, 0.5, 0.5]
            }
        );
        assert_eq!(physics.friction, 0.8);
        assert_eq!(physics.density, 1.0);
        assert_eq!(physics.gravity_scale, 1.0);
        assert_eq!(physics.collision_memberships, u32::MAX);
        assert_eq!(physics.collision_filters, u32::MAX);
        assert!(physics.contact_force_threshold.is_none());
        assert!(scene.entities[1].physics.is_none());
    }

    #[test]
    fn audio_sources_and_zones_parse_with_defaults_and_round_trip() {
        let input = r#"
SceneBuilder(
    entities: [],
    materials: {},
    audio_sources: [
        SceneAudioSource(
            id: Some("ambience"),
            label: Some("Room ambience"),
            clip: "Audio/room_ambience.wav",
            position: (30.0, 2.0, 0.0),
            bus: Ambient,
            volume: 0.5,
            looping: true,
            min_distance: 1.5,
            max_distance: 16.0,
            hrtf: (
                enabled: true,
                quality: High,
            ),
        ),
    ],
    audio_zones: [
        SceneAudioZone(
            id: Some("room"),
            label: Some("Audio room"),
            shape: Box(half_extents: (5.0, 5.0, 5.0)),
            position: (30.0, 5.0, 0.0),
            priority: 2,
            acoustics: Cave,
            isolation: 0.55,
            trigger: Some(SceneAudioTrigger(
                clip: "Audio/room_enter.wav",
                mode: EveryEnter,
                volume: 0.85,
                cooldown: 0.5,
            )),
        ),
    ],
)
"#;
        let scene = SceneBuilder::from_ron(input).expect("audio scene must parse");
        assert_eq!(scene.audio_sources.len(), 1);
        assert_eq!(scene.audio_zones.len(), 1);

        let source = &scene.audio_sources[0];
        assert_eq!(source.clip, "Audio/room_ambience.wav");
        assert_eq!(source.position, [30.0, 2.0, 0.0]);
        assert_eq!(source.bus, SceneAudioBus::Ambient);
        assert_eq!(source.volume, 0.5);
        assert_eq!(source.playback_rate, 1.0);
        assert!(source.looping);
        assert!(source.spatial);
        assert_eq!(source.attenuation, SceneAudioAttenuation::Linear);
        assert_eq!(source.min_distance, 1.5);
        assert_eq!(source.max_distance, 16.0);
        assert!(source.hrtf.enabled);
        assert_eq!(source.hrtf.quality, SceneAudioHrtfQuality::High);
        assert!(source.autoplay);

        let zone = &scene.audio_zones[0];
        assert_eq!(
            zone.shape,
            SceneAudioZoneShape::Box {
                half_extents: [5.0, 5.0, 5.0]
            }
        );
        assert_eq!(zone.position, [30.0, 5.0, 0.0]);
        assert_eq!(zone.rotation, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(zone.priority, 2);
        assert_eq!(zone.acoustics, SceneAudioAcoustics::Cave);
        assert_eq!(zone.isolation, 0.55);
        assert!(zone.audible_outside);
        assert!(zone.enabled);
        let trigger = zone.trigger.as_ref().expect("trigger");
        assert_eq!(trigger.clip, "Audio/room_enter.wav");
        assert_eq!(trigger.bus, SceneAudioBus::Sfx);
        assert_eq!(trigger.mode, SceneAudioTriggerMode::EveryEnter);
        assert_eq!(trigger.volume, 0.85);
        assert_eq!(trigger.cooldown, 0.5);

        round_trip_formats(&scene);
    }

    #[test]
    fn audio_defaults_and_legacy_scenes_parse_without_audio_fields() {
        let source = SceneAudioSource {
            clip: "Audio/click.wav".into(),
            ..Default::default()
        };
        assert_eq!(source.bus, SceneAudioBus::Sfx);
        assert_eq!(source.volume, 1.0);
        assert_eq!(source.playback_rate, 1.0);
        assert!(!source.looping);
        assert!(source.spatial);
        assert_eq!(source.attenuation, SceneAudioAttenuation::Linear);
        assert_eq!(source.min_distance, 1.0);
        assert_eq!(source.max_distance, 100.0);
        assert!(source.lowpass);
        assert_eq!(source.spatialization_strength, 1.0);
        assert!(!source.doppler);
        assert_eq!(source.doppler_strength, 1.0);
        assert_eq!(source.speed_of_sound, 343.0);
        assert_eq!(source.max_doppler_ratio, 2.0);
        assert!(!source.hrtf.enabled);
        assert_eq!(source.hrtf.quality, SceneAudioHrtfQuality::Medium);
        assert!(source.occlusion);
        assert_eq!(source.occlusion_lowpass, 800.0);
        assert_eq!(source.occlusion_gain, 0.35);
        assert!(source.autoplay);

        let zone = SceneAudioZone::default();
        assert_eq!(
            zone.shape,
            SceneAudioZoneShape::Box {
                half_extents: [5.0, 5.0, 5.0]
            }
        );
        assert_eq!(zone.priority, 0);
        assert_eq!(zone.acoustics, SceneAudioAcoustics::Hall);
        assert_eq!(zone.isolation, 0.0);
        assert!(zone.audible_outside);
        assert!(zone.enabled);
        assert!(zone.trigger.is_none());

        let legacy =
            SceneBuilder::from_ron(r#"SceneBuilder(entities: [], materials: {}, lights: [])"#)
                .expect("legacy scene without audio must parse");
        assert!(legacy.audio_sources.is_empty());
        assert!(legacy.audio_zones.is_empty());
        let serialized = legacy.to_ron().unwrap();
        assert!(!serialized.contains("audio_sources"));
        assert!(!serialized.contains("audio_zones"));

        let mut built = SceneBuilder::new();
        built
            .add_audio_source(source.clone())
            .add_audio_zone(SceneAudioZone {
                trigger: Some(SceneAudioTrigger::default()),
                ..Default::default()
            });
        assert_eq!(built.audio_sources, vec![source]);
        assert_eq!(built.audio_zones.len(), 1);
        round_trip_formats(&built);
    }

    #[test]
    fn audio_bus_names_map_builtins_and_custom() {
        assert_eq!(SceneAudioBus::default(), SceneAudioBus::Sfx);
        assert_eq!(SceneAudioBus::from_name("ambient"), SceneAudioBus::Ambient);
        assert_eq!(
            SceneAudioBus::from_name("radio"),
            SceneAudioBus::Custom("radio".into())
        );
        assert_eq!(SceneAudioBus::Custom("radio".into()).name(), "radio");
    }

    #[test]
    fn physics_settings_round_trip_and_default_when_omitted() {
        let mut scene = SceneBuilder::new();
        scene.add_entity(EntityDescriptor {
            id: Some("crate".into()),
            label: Some("Crate".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "red".into(),
            transform: TransformDef::default(),
            material_override: None,
            physics: Some(ScenePhysics {
                motion: SceneMotion::Dynamic,
                collider: SceneCollider::Ball { radius: 0.5 },
                sensor: true,
                friction: 0.8,
                restitution: 0.25,
                density: 2.5,
                gravity_scale: 0.5,
                linear_damping: 0.1,
                angular_damping: 0.2,
                collision_memberships: 0b0010,
                collision_filters: 0b0101,
                contact_force_threshold: Some(12.0),
            }),
        });
        round_trip_formats(&scene);
        let physics = scene.entities[0].physics.as_ref().unwrap();
        assert_eq!(physics.density, 2.5);
        assert_eq!(physics.gravity_scale, 0.5);
        assert_eq!(physics.linear_damping, 0.1);
        assert_eq!(physics.angular_damping, 0.2);
        assert_eq!(physics.collision_memberships, 0b0010);
        assert_eq!(physics.collision_filters, 0b0101);
        assert_eq!(physics.contact_force_threshold, Some(12.0));
    }

    fn round_trip_formats<T>(value: &T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let baseline = serde_json::to_value(value).expect("baseline value");
        for format in DocumentFormat::ALL {
            let source = format
                .serialize(value)
                .unwrap_or_else(|error| panic!("{}: {error}", format.name()));
            let parsed: T = format
                .parse(&source)
                .unwrap_or_else(|error| panic!("{}: {error}\n{source}", format.name()));
            assert_eq!(
                serde_json::to_value(&parsed).expect("parsed value"),
                baseline,
                "{}",
                format.name()
            );
        }
    }

    #[derive(serde::Deserialize)]
    struct ExampleSceneDocument {
        version: u32,
        kind: ExampleSceneKind,
        content: ExampleSceneContent,
    }

    #[derive(serde::Deserialize)]
    enum ExampleSceneKind {
        Scene3D,
    }

    #[derive(serde::Deserialize)]
    enum ExampleSceneContent {
        Scene3D(SceneBuilder),
    }

    #[test]
    fn example_scene_round_trips_through_every_format() {
        let source = include_str!("../../../../Examples/all-in-one/Assets/Scenes/procgeo_demo.ron");
        let document: ExampleSceneDocument =
            ron::from_str(source).expect("example scene envelope parses");
        assert_eq!(document.version, 1);
        assert!(matches!(document.kind, ExampleSceneKind::Scene3D));
        let ExampleSceneContent::Scene3D(scene) = document.content;
        round_trip_formats(&scene);
    }

    #[test]
    fn empty_scene_round_trips_through_every_format() {
        round_trip_formats(&SceneBuilder::new());
    }

    #[test]
    fn unit_material_and_collider_variants_round_trip() {
        let mut scene = SceneBuilder::new();
        scene.add_material("grid", SceneMaterial::GridWireframe);
        scene.add_entity(EntityDescriptor {
            id: Some("crate".into()),
            label: None,
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "grid".into(),
            transform: TransformDef::default(),
            material_override: None,
            physics: Some(ScenePhysics {
                motion: SceneMotion::Dynamic,
                collider: SceneCollider::Cuboid {
                    half_extents: [0.5, 0.5, 0.5],
                },
                ..Default::default()
            }),
        });
        round_trip_formats(&scene);
    }

    #[test]
    fn colour_alpha_selects_the_blended_path() {
        let opaque = SceneMaterial::Color {
            albedo: [1.0, 0.0, 0.0, 1.0],
            metallic: 0.0,
            roughness: 0.5,
        }
        .into_material_shader();
        let transparent = SceneMaterial::Color {
            albedo: [1.0, 0.0, 0.0, 0.35],
            metallic: 0.0,
            roughness: 0.5,
        }
        .into_material_shader();

        assert_eq!(opaque.alpha_mode, ignit_material_shader::AlphaMode::Opaque);
        assert_eq!(
            transparent.alpha_mode,
            ignit_material_shader::AlphaMode::Blend
        );
    }

    #[test]
    fn all_shapes_generate_mesh() {
        let shapes = vec![
            SceneShape::Box { size: [1.0; 3] },
            SceneShape::Plane {
                size: [2.0, 2.0],
                subdivisions: 2,
            },
            SceneShape::UvSphere {
                radius: 1.0,
                segments: 8,
                rings: 6,
            },
            SceneShape::Icosphere {
                radius: 1.0,
                subdivisions: 2,
            },
            SceneShape::Cylinder {
                radius: 0.5,
                height: 1.0,
                segments: 8,
            },
            SceneShape::Cone {
                radius: 0.5,
                height: 1.0,
                segments: 8,
            },
            SceneShape::Torus {
                major_radius: 1.0,
                minor_radius: 0.3,
                major_segments: 8,
                minor_segments: 6,
            },
            SceneShape::Capsule {
                radius: 0.5,
                height: 1.0,
                segments: 8,
                rings: 6,
            },
            SceneShape::Disk {
                radius: 1.0,
                segments: 8,
            },
            SceneShape::Terrain {
                width: 10.0,
                depth: 8.0,
                height: 2.0,
                subdivisions: 8,
                seed: 7,
            },
            SceneShape::Grid {
                width: 10.0,
                depth: 10.0,
                cols: 4,
                rows: 4,
            },
        ];

        for shape in &shapes {
            let mesh = shape.generate();
            assert!(
                !mesh.vertices.is_empty(),
                "{:?} generated empty vertices",
                shape
            );
            assert!(
                !mesh.indices.is_empty(),
                "{:?} generated empty indices",
                shape
            );
            assert!(
                mesh.indices.len() % 3 == 0,
                "{:?} indices not multiple of 3",
                shape
            );
        }
    }

    #[test]
    fn groups_parent_children_and_resolve_world_transforms() {
        let mut scene = SceneBuilder::new();
        scene.add_group(SceneGroup {
            id: Some("group".into()),
            label: Some("Group".into()),
            transform: TransformDef {
                position: [10.0, 0.0, 0.0],
                ..Default::default()
            },
        });
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: Some("child".into()),
            label: Some("Child".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef {
                position: [1.0, 2.0, 0.0],
                ..Default::default()
            },
            material_override: None,
        });
        scene.set_parent("child", Some("group")).unwrap();
        scene.set_parent("group", Some("child")).unwrap_err();
        assert_eq!(scene.children_of("group"), vec!["child"]);
        assert_eq!(
            scene.world_transform("child").unwrap().position,
            [11.0, 2.0, 0.0]
        );
        scene.validate_hierarchy().unwrap();

        let encoded = scene.to_ron().unwrap();
        let decoded = SceneBuilder::from_ron(&encoded).unwrap();
        assert_eq!(decoded.parents, scene.parents);
        assert_eq!(
            decoded.world_transform("child").unwrap().position,
            [11.0, 2.0, 0.0]
        );
    }
}
