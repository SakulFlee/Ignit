mod material;
pub use material::*;

mod format;
#[allow(unused_imports)]
pub use format::*;

use std::collections::HashMap;
use std::sync::Arc;

use cgmath::{Quaternion, Vector3};
use ignit_material_shader::MaterialShaderDescriptor;
use ignit_math::Transform;
use ignit_mesh::MeshDescriptor;
use ignit_serialization::DocumentFormat;

use crate::shapes;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Entity")]
pub struct EntityDescriptor {
    /// Stable editor identity. Assigned on first editor save when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: Option<String>,
    pub shape: SceneShape,
    pub material: String,
    pub transform: TransformDef,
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
    Cuboid { half_extents: [f32; 3] },
    /// Sphere in metres.
    Ball { radius: f32 },
    /// Capsule aligned with +Y.
    Capsule { half_height: f32, radius: f32 },
}

/// Physics settings attached to a procedural scene entity.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScenePhysics {
    #[serde(default)]
    pub motion: SceneMotion,
    #[serde(default)]
    pub collider: SceneCollider,
    /// Sensors report overlaps but do not resolve contacts.
    #[serde(default)]
    pub sensor: bool,
    #[serde(default = "default_friction")]
    pub friction: f32,
    #[serde(default)]
    pub restitution: f32,
}

fn default_friction() -> f32 {
    0.5
}

impl Default for ScenePhysics {
    fn default() -> Self {
        Self {
            motion: SceneMotion::Static,
            collider: SceneCollider::Auto,
            sensor: false,
            friction: default_friction(),
            restitution: 0.0,
        }
    }
}

/// Light kinds supported by the procedural scene format.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SceneLightKind {
    #[default]
    Point,
    Directional,
    Spot,
}

/// First-class light stored next to scene geometry.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneLight {
    pub id: Option<String>,
    pub label: Option<String>,
    pub kind: SceneLightKind,
    pub color: [f32; 3],
    pub intensity: f32,
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub range: f32,
    pub inner_cone_angle: f32,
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
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneCamera {
    pub id: Option<String>,
    pub label: Option<String>,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub fovy_degrees: f32,
    pub near: f32,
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
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SceneEnvironment {
    pub sky: Option<String>,
    pub ambient: [f32; 3],
    pub intensity: f32,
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

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Transform")]
pub struct TransformDef {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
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

impl From<Transform> for TransformDef {
    fn from(t: Transform) -> Self {
        Self {
            position: [t.position.x, t.position.y, t.position.z],
            rotation: [t.rotation.s, t.rotation.v.x, t.rotation.v.y, t.rotation.v.z],
            scale: [t.scale.x, t.scale.y, t.scale.z],
        }
    }
}

/// A glTF asset imported into the scene.
///
/// `path` is relative to the asset root managed by the [`FileManager`], so a
/// model normally lives at `Models/<name>.glb`. `transform` is composed under
/// the asset's own node transforms, which keeps authored node offsets intact
/// while still placing the model in the scene.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename = "Model")]
pub struct SceneModel {
    /// Stable editor identity. Assigned on first editor save when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: Option<String>,
    pub path: String,
    pub transform: TransformDef,
}

/// One glTF file and the placements it should be instanced at.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneModelImport {
    pub path: String,
    pub placements: Vec<Transform>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SceneShape {
    Plane {
        size: [f32; 2],
        subdivisions: u32,
    },
    #[serde(rename = "Cube")]
    Box {
        size: [f32; 3],
    },
    UvSphere {
        radius: f32,
        segments: u32,
        rings: u32,
    },
    Icosphere {
        radius: f32,
        subdivisions: u32,
    },
    Cylinder {
        radius: f32,
        height: f32,
        segments: u32,
    },
    Cone {
        radius: f32,
        height: f32,
        segments: u32,
    },
    Torus {
        major_radius: f32,
        minor_radius: f32,
        major_segments: u32,
        minor_segments: u32,
    },
    Capsule {
        radius: f32,
        height: f32,
        segments: u32,
        rings: u32,
    },
    Disk {
        radius: f32,
        segments: u32,
    },
    Grid {
        width: f32,
        depth: f32,
        cols: u32,
        rows: u32,
    },
}

impl SceneShape {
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
            SceneShape::Grid {
                width,
                depth,
                cols,
                rows,
            } => shapes::grid(width, depth, cols, rows),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SceneBuilder {
    pub entities: Vec<EntityDescriptor>,
    pub materials: HashMap<String, SceneMaterial>,
    /// External glTF assets placed in the scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<SceneModel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<SceneLight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<SceneCamera>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<SceneEnvironment>,
}

impl SceneBuilder {
    pub fn new() -> Self {
        Self {
            entities: Vec::new(),
            materials: HashMap::new(),
            models: Vec::new(),
            lights: Vec::new(),
            camera: None,
            environment: None,
        }
    }

    pub fn add_model(&mut self, model: SceneModel) -> &mut Self {
        self.models.push(model);
        self
    }

    pub fn add_light(&mut self, light: SceneLight) -> &mut Self {
        self.lights.push(light);
        self
    }

    pub fn set_camera(&mut self, camera: Option<SceneCamera>) -> &mut Self {
        self.camera = camera;
        self
    }

    pub fn set_environment(&mut self, environment: Option<SceneEnvironment>) -> &mut Self {
        self.environment = environment;
        self
    }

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
            let placement = Transform::from(model.transform.clone());
            if let Some(existing) = imports.iter_mut().find(|entry| entry.path == model.path) {
                existing.placements.push(placement);
            } else {
                imports.push(SceneModelImport {
                    path: model.path.clone(),
                    placements: vec![placement],
                });
            }
        }

        imports
    }

    pub fn add_material(&mut self, name: &str, material: SceneMaterial) -> &mut Self {
        self.materials.insert(name.to_string(), material);
        self
    }

    pub fn build(&self) -> Vec<(MeshDescriptor, Arc<MaterialShaderDescriptor>, Transform)> {
        let mut result = Vec::new();

        for entity in &self.entities {
            let mesh = entity.shape.generate();

            let material =
                self.materials
                    .get(&entity.material)
                    .cloned()
                    .unwrap_or(SceneMaterial::Color {
                        albedo: [0.5, 0.5, 0.5, 1.0],
                        metallic: 0.0,
                        roughness: 0.5,
                    });

            let mat_desc = material.into_material_shader();
            let transform = Transform::from(entity.transform.clone());

            result.push((mesh, mat_desc, transform));
        }

        result
    }

    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        format.serialize(self)
    }

    pub fn from_source(input: &str, format: DocumentFormat) -> Result<Self, String> {
        format.parse(input)
    }

    pub fn to_ron(&self) -> Result<String, ron::Error> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
    }

    pub fn from_ron(input: &str) -> Result<Self, ron::error::SpannedError> {
        ron::from_str(input)
    }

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
        assert!(scene.entities[1].physics.is_none());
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

    #[test]
    fn example_scene_round_trips_through_every_format() {
        let source = include_str!("../../../../Examples/all-in-one/Assets/Scenes/procgeo_demo.ron");
        let scene = SceneBuilder::from_ron(source).expect("example scene parses");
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
}
