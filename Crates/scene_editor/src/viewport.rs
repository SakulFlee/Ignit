//! Reusable 3D scene viewport: preview spawning, orbit controls, and picking.
//!
//! The standalone scene editor and the unified editor application share this
//! type. It owns the preview entities for the active scene document and keeps
//! an editor camera independent from the scene's own authoring camera.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cgmath::{
    InnerSpace, Matrix4, Point3, Quaternion, Rad, Rotation3, SquareMatrix, Vector3, Vector4,
};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CameraDirty, CameraStore, CursorGrabState, DeltaTime,
    EditorCamera, EngineEvent, EngineEvents, LightDescriptor, LightDirty, ModelDescriptor,
    ModelDirty, ModelInstances, Position, Rotation,
};
use ignit_editor::EditorShell;
use ignit_importer_gltf::{GltfImport, GltfImportTask, GltfImporter};
use ignit_light::LightType;
use ignit_math::Transform as MathTransform;
use ignit_model::ModelDescriptor as ImportedModel;
use ignit_procgeo::scene::{SceneBuilder, SceneShape, TransformDef};
use ignit_ui::{
    FLOATING_VIEWPORT_BODY, UiDimension, UiDockState, UiEdges, UiHandle, UiId, UiInputCapture,
    UiInputState, UiKey, UiLayout, UiPoint, UiRect, UiStyle, UiViewportRect,
};

use crate::document::SceneEditorDocument;

/// Orbit camera used by the editor viewport.
#[derive(Clone, Debug)]
pub struct OrbitCamera {
    /// World-space point the camera orbits and looks at.
    pub target: Point3<f32>,
    /// Horizontal orbit angle in radians.
    pub yaw: f32,
    /// Vertical orbit angle in radians, positive looking down from above.
    pub pitch: f32,
    /// Distance from `target` in world units.
    pub distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Point3::new(0.0, 1.0, 0.0),
            yaw: 0.6,
            pitch: 0.35,
            distance: 8.0,
        }
    }
}

impl OrbitCamera {
    /// World-space camera position for the current target, angles, and
    /// distance.
    pub fn position(&self) -> Point3<f32> {
        let horizontal = self.distance * self.pitch.cos();
        Point3::new(
            self.target.x + horizontal * self.yaw.sin(),
            self.target.y + self.distance * self.pitch.sin(),
            self.target.z + horizontal * self.yaw.cos(),
        )
    }
}

/// Camera mode used by the editor viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewportCameraMode {
    /// Orbit around a target with pan, orbit, and wheel zoom.
    #[default]
    Orbit,
    /// Continuous free-flight with WASD/QE movement and mouse look.
    Fly,
}

/// Free-flight camera pose.
///
/// Yaw and pitch use the same convention as [`OrbitCamera`], so switching
/// between the two modes does not rotate the view.
#[derive(Clone, Copy, Debug)]
pub struct FlyCamera {
    /// World-space camera position.
    pub position: Point3<f32>,
    /// Horizontal look angle in radians, using the same convention as
    /// [`OrbitCamera::yaw`].
    pub yaw: f32,
    /// Vertical look angle in radians, using the same convention as
    /// [`OrbitCamera::pitch`].
    pub pitch: f32,
}

impl FlyCamera {
    /// Unit view direction for the current yaw and pitch.
    pub fn direction(&self) -> Vector3<f32> {
        let horizontal = self.pitch.cos();
        Vector3::new(
            -self.yaw.sin() * horizontal,
            -self.pitch.sin(),
            -self.yaw.cos() * horizontal,
        )
    }

    fn from_orbit(orbit: &OrbitCamera) -> Self {
        Self {
            position: orbit.position(),
            yaw: orbit.yaw,
            pitch: orbit.pitch,
        }
    }

    /// Points the camera at `target`, keeping its current position.
    fn look_at(&mut self, target: Point3<f32>, pitch_limit: f32) {
        let offset = target - self.position;
        if offset.magnitude2() < 1.0e-8 {
            return;
        }
        let direction = offset.normalize();
        self.yaw = (-direction.x).atan2(-direction.z);
        let limit = pitch_limit.abs();
        self.pitch = (-direction.y).asin().clamp(-limit, limit);
    }
}

/// Tunable free-flight controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportCameraControls {
    /// Movement speed in world units per second.
    pub move_speed: f32,
    /// Movement multiplier while Shift is held.
    pub boost_multiplier: f32,
    /// Mouse-look sensitivity in radians per pixel of pointer movement.
    pub look_sensitivity: f32,
    /// Maximum absolute free-flight pitch in radians.
    pub pitch_limit: f32,
    /// Wheel step that scales [`move_speed`](Self::move_speed) in free-flight.
    pub speed_step: f32,
}

impl Default for ViewportCameraControls {
    fn default() -> Self {
        Self {
            move_speed: 6.0,
            boost_multiplier: 3.0,
            look_sensitivity: 0.0035,
            pitch_limit: 1.5,
            speed_step: 1.15,
        }
    }
}

/// What a viewport click resolved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportPick {
    /// A scene entity was under the pointer and is now selected.
    Entity(String),
    /// The click landed on empty space and cleared the selection.
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneDragMode {
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Debug)]
struct SceneDrag {
    id: String,
    mode: SceneDragMode,
    start_pointer: UiPoint,
    plane_normal: Vector3<f32>,
    plane_point: Point3<f32>,
    grab_offset: Vector3<f32>,
    base_rotation: Quaternion<f32>,
    base_scale: Vector3<f32>,
    moved: bool,
}

#[derive(Clone, Debug)]
struct PreviewModel {
    id: Option<String>,
    descriptor: ignit_procgeo::scene::EntityDescriptor,
    material: Option<ignit_procgeo::scene::SceneMaterial>,
    entity: Entity,
    /// True when the viewport spawned the entity itself, false when it adopted
    /// an existing scene entity from the host world.
    owned: bool,
}

#[derive(Clone, Debug)]
struct PreviewAssetPart {
    entity: Entity,
    owned: bool,
    local_transforms: Vec<MathTransform>,
    /// Existing game instances adopted for this placement, keyed by ULID with
    /// the template-local transform that maps to each instance.
    adopted: Vec<(ulid::Ulid, MathTransform)>,
    local_min: Vector3<f32>,
    local_max: Vector3<f32>,
}

#[derive(Clone, Debug)]
struct PreviewAssetModel {
    id: Option<String>,
    path: String,
    transform: TransformDef,
    parts: Vec<PreviewAssetPart>,
}

#[derive(Clone, Debug)]
struct ModelPartPickBounds {
    local_min: Vector3<f32>,
    local_max: Vector3<f32>,
    transforms: Vec<MathTransform>,
}

#[derive(Clone, Debug)]
struct ModelPickBounds {
    id: String,
    parts: Vec<ModelPartPickBounds>,
}

/// Pick bounds for imported models in the active preview, keyed by document
/// model ID. Rebuilt by [`SceneViewport::sync`] and read by click picking.
#[derive(Clone, Debug, Default)]
struct SceneModelPickBounds(Vec<ModelPickBounds>);

#[derive(Clone, Debug, Default)]
struct PreviewEntities {
    models: Vec<PreviewModel>,
    asset_models: Vec<PreviewAssetModel>,
    lights: Vec<(ignit_procgeo::scene::SceneLight, Entity)>,
    camera: Option<Entity>,
}

/// Live 3D viewport state for the scene editor.
#[derive(Clone, Debug)]
pub struct SceneViewport {
    preview: PreviewEntities,
    imported_models: HashMap<String, Arc<Vec<ImportedModel>>>,
    revision: u64,
    /// Orbit-mode camera and pivot.
    pub orbit: OrbitCamera,
    /// Free-flight camera pose.
    pub fly: FlyCamera,
    /// Active camera mode.
    pub mode: ViewportCameraMode,
    /// Tunable free-flight controls.
    pub controls: ViewportCameraControls,
    /// Grab state to restore when free-flight releases the cursor.
    grab_restore: Option<bool>,
    fly_toggle_held: bool,
    fly_look_active: bool,
    fly_look_skip: bool,
    press_start: Option<UiPoint>,
    orbit_drag: Option<UiPoint>,
    pan_drag: Option<UiPoint>,
    scene_drag: Option<SceneDrag>,
}

impl Default for SceneViewport {
    fn default() -> Self {
        let orbit = OrbitCamera::default();
        Self {
            preview: PreviewEntities::default(),
            imported_models: HashMap::new(),
            revision: u64::MAX,
            fly: FlyCamera::from_orbit(&orbit),
            orbit,
            mode: ViewportCameraMode::default(),
            controls: ViewportCameraControls::default(),
            grab_restore: None,
            fly_toggle_held: false,
            fly_look_active: false,
            fly_look_skip: false,
            press_start: None,
            orbit_drag: None,
            pan_drag: None,
            scene_drag: None,
        }
    }
}

impl SceneViewport {
    /// Creates a viewport in the default orbit mode with no preview entities.
    ///
    /// ```
    /// use ignit_scene_editor::{SceneViewport, ViewportCameraMode};
    ///
    /// let viewport = SceneViewport::new();
    /// assert_eq!(viewport.mode, ViewportCameraMode::Orbit);
    /// assert!(!viewport.is_flying());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether free-flight is active.
    pub fn is_flying(&self) -> bool {
        self.mode == ViewportCameraMode::Fly
    }

    /// Toggles between orbit and free-flight.
    ///
    /// Entering free-flight starts from the current orbit pose and grabs the
    /// cursor; leaving it restores the pose and the previous grab state.
    pub fn toggle_camera_mode(&mut self, world: &mut World) {
        let next = if self.is_flying() {
            ViewportCameraMode::Orbit
        } else {
            ViewportCameraMode::Fly
        };
        self.set_camera_mode(world, next);
    }

    /// Switches the viewport camera mode without moving the camera.
    pub fn set_camera_mode(&mut self, world: &mut World, mode: ViewportCameraMode) {
        if mode == self.mode {
            return;
        }
        match mode {
            ViewportCameraMode::Fly => {
                self.fly = FlyCamera::from_orbit(&self.orbit);
                let previous = world
                    .get_resource::<CursorGrabState>()
                    .map(|state| state.0)
                    .unwrap_or(false);
                self.grab_restore = Some(previous);
                set_cursor_grabbed(world, true);
                self.fly_look_active = false;
                self.fly_look_skip = true;
            }
            ViewportCameraMode::Orbit => {
                self.sync_orbit_from_fly();
                if let Some(previous) = self.grab_restore.take() {
                    set_cursor_grabbed(world, previous);
                }
                self.fly_look_active = false;
            }
        }
        self.mode = mode;
        self.press_start = None;
        self.orbit_drag = None;
        self.pan_drag = None;
        self.scene_drag = None;
    }

    /// Returns to orbit mode and releases a cursor grab owned by free-flight.
    pub fn exit_free_flight(&mut self, world: &mut World) {
        self.set_camera_mode(world, ViewportCameraMode::Orbit);
    }

    /// Whether free-flight currently owns the cursor.
    ///
    /// The grab can be released externally (for example by the Alt cursor
    /// toggle), so consult the live cursor state rather than only remembering
    /// that this viewport requested the grab. A missing resource falls back
    /// to the viewport's own grab bookkeeping.
    fn owns_pointer(&self, world: &World) -> bool {
        self.is_flying()
            && self.grab_restore.is_some()
            && world
                .get_resource::<CursorGrabState>()
                .is_none_or(|state| state.0)
    }

    /// Moves the orbit pivot in front of the free-flight camera.
    ///
    /// Keeps the camera exactly where it is so toggling back to orbit does not
    /// jump; the pivot becomes the point the camera was looking towards.
    fn sync_orbit_from_fly(&mut self) {
        self.orbit.target = self.fly.position + self.fly.direction() * self.orbit.distance;
        self.orbit.yaw = self.fly.yaw;
        self.orbit.pitch = self.fly.pitch;
    }

    /// Current camera position and rotation for the active mode.
    fn pose(&self) -> (Point3<f32>, cgmath::Quaternion<f32>) {
        match self.mode {
            ViewportCameraMode::Orbit => {
                let position = self.orbit.position();
                let direction = (self.orbit.target - position).normalize();
                (position, look_rotation(direction))
            }
            ViewportCameraMode::Fly => (self.fly.position, look_rotation(self.fly.direction())),
        }
    }

    /// Marks the preview stale so the next [`sync`](Self::sync) respawns it.
    pub fn invalidate(&mut self) {
        self.revision = u64::MAX;
    }

    /// Revision of the document currently shown in the viewport.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Rebuilds preview entities when the document revision changed.
    pub fn sync(&mut self, world: &mut World, scene: &SceneBuilder, revision: u64) {
        if revision == self.revision {
            return;
        }
        // Keep the editor camera alive across edits: recreating it on every
        // undo or duplicate disturbs camera realization and lighting.
        self.revision = revision;

        let built = scene.build();
        let mut previous = std::mem::take(&mut self.preview.models);
        let mut claimed: HashSet<Entity> = previous.iter().map(|model| model.entity).collect();
        claimed.extend(
            self.preview
                .asset_models
                .iter()
                .flat_map(|model| model.parts.iter().map(|part| part.entity)),
        );
        let mut next = Vec::with_capacity(scene.entities.len());
        for (entity, (mesh, material, transform)) in scene.entities.iter().zip(built) {
            let material_spec = scene.materials.get(&entity.material).cloned();
            if let Some(index) = previous.iter().position(|model| {
                model.id == entity.id
                    && model.descriptor.shape == entity.shape
                    && model.material == material_spec
            }) {
                // Transform-only edits keep the existing realization and just
                // move its instance. This avoids entity churn while dragging a
                // position field and keeps picking/selection stable.
                let mut model = previous.remove(index);
                update_preview_instance(world, model.entity, transform);
                model.descriptor = entity.clone();
                next.push(model);
                continue;
            }
            if let Some(index) = previous.iter().position(|model| model.id == entity.id) {
                let old = previous.remove(index);
                claimed.remove(&old.entity);
                world.despawn_entity(&old.entity);
            }
            let mesh = std::sync::Arc::new(mesh);
            // In an in-game editor overlay, the host game usually already
            // spawned the same scene. Adopt that entity instead of spawning a
            // duplicate preview, so moves and edits stay visible in-game.
            let adopted = find_existing_model(world, &mesh, &material, &transform, &claimed);
            if let Some(world_entity) = adopted {
                claimed.insert(world_entity);
                let label = entity
                    .label
                    .clone()
                    .or_else(|| entity.id.clone())
                    .unwrap_or_else(|| "scene entity".to_string());
                let _ = world.attach_component(
                    &world_entity,
                    ModelDescriptor {
                        label,
                        mesh: std::sync::Arc::clone(&mesh),
                        materials: vec![material],
                    },
                );
                update_preview_instance(world, world_entity, transform);
                next.push(PreviewModel {
                    id: entity.id.clone(),
                    descriptor: entity.clone(),
                    material: material_spec,
                    entity: world_entity,
                    owned: false,
                });
                continue;
            }
            let world_entity = world.spawn_entity();
            claimed.insert(world_entity);
            let label = entity
                .label
                .clone()
                .or_else(|| entity.id.clone())
                .unwrap_or_else(|| "scene entity".to_string());
            let _ = world.attach_component(
                &world_entity,
                ModelDescriptor {
                    label,
                    mesh,
                    materials: vec![material],
                },
            );
            update_preview_instance(world, world_entity, transform);
            next.push(PreviewModel {
                id: entity.id.clone(),
                descriptor: entity.clone(),
                material: material_spec,
                entity: world_entity,
                owned: true,
            });
        }
        for model in previous {
            world.despawn_entity(&model.entity);
        }
        self.preview.models = next;

        let lights_match = self.preview.lights.len() == scene.lights.len()
            && self
                .preview
                .lights
                .iter()
                .zip(&scene.lights)
                .all(|((old, _), new)| old == new);
        if !lights_match {
            self.despawn_lights(world);
            for light in &scene.lights {
                let entity = world.spawn_entity();
                let light_type = match light.kind {
                    ignit_procgeo::scene::SceneLightKind::Point => LightType::Point {
                        intensity: light.intensity,
                    },
                    ignit_procgeo::scene::SceneLightKind::Directional => LightType::Directional {
                        intensity: light.intensity,
                    },
                    ignit_procgeo::scene::SceneLightKind::Spot => LightType::Spot {
                        intensity: light.intensity,
                        inner_cone_angle: light.inner_cone_angle,
                        outer_cone_angle: light.outer_cone_angle,
                    },
                };
                let _ = world.attach_component(
                    &entity,
                    LightDescriptor {
                        light_type,
                        color: Vector3::new(light.color[0], light.color[1], light.color[2]),
                        direction: Vector3::new(
                            light.direction[0],
                            light.direction[1],
                            light.direction[2],
                        )
                        .normalize(),
                        range: light.range,
                    },
                );
                let _ = world.attach_component(
                    &entity,
                    Position(Point3::new(
                        light.position[0],
                        light.position[1],
                        light.position[2],
                    )),
                );
                let _ = world.attach_component(&entity, LightDirty(true));
                self.preview.lights.push((light.clone(), entity));
            }
        }

        self.sync_asset_models(world, scene);

        if self.preview.camera.is_some() {
            self.update_camera(world);
            return;
        }
        let (camera_position, rotation) = self.pose();
        let camera = world.spawn_entity();
        let _ = world.attach_component(
            &camera,
            CameraDescriptor {
                label: "Scene editor camera".into(),
                aspect: 16.0 / 9.0,
                fovy: Rad(45_f32.to_radians()),
                projection_mode: Default::default(),
                ortho_height: 10.0,
                near: 0.1,
                far: 500.0,
                global_gamma: 2.2,
            },
        );
        let _ = world.attach_component(&camera, Position(camera_position));
        let _ = world.attach_component(&camera, Rotation(rotation));
        let _ = world.attach_component(&camera, CameraDirty(true));
        let _ = world.attach_component(&camera, EditorCamera);
        world.insert_resource(ActiveCamera(camera));
        self.preview.camera = Some(camera);
    }

    /// Rebuilds imported glTF preview entities and their pick bounds.
    ///
    /// Imported assets are cached by path so moving or editing a placement does
    /// not re-decode the file. Transform-only edits reuse the existing preview
    /// entities and update their instance transforms in place.
    fn sync_asset_models(&mut self, world: &mut World, scene: &SceneBuilder) {
        let mut previous = std::mem::take(&mut self.preview.asset_models);
        let mut claimed_entities: HashSet<Entity> = self
            .preview
            .models
            .iter()
            .map(|model| model.entity)
            .collect();
        claimed_entities.extend(
            previous
                .iter()
                .flat_map(|model| model.parts.iter().filter(|part| part.owned))
                .map(|part| part.entity),
        );
        let mut claimed_instances: HashSet<(Entity, ulid::Ulid)> = HashSet::new();
        let mut next = Vec::with_capacity(scene.models.len());
        for (index, model) in scene.models.iter().enumerate() {
            let id = model.id.clone().or(Some(format!("model_{index}")));
            let placement = MathTransform::from(model.transform.clone());
            if let Some(position) = previous
                .iter()
                .position(|entry| entry.id == id && entry.path == model.path)
            {
                let mut entry = previous.remove(position);
                for part in &entry.parts {
                    apply_asset_transform(world, part, &placement);
                }
                entry.transform = model.transform.clone();
                next.push(entry);
                continue;
            }
            if let Some(position) = previous.iter().position(|entry| entry.id == id) {
                for part in previous.remove(position).parts {
                    if part.owned {
                        world.despawn_entity(&part.entity);
                    }
                }
            }
            let templates = if let Some(templates) = self.imported_models.get(&model.path) {
                Arc::clone(templates)
            } else {
                let result = GltfImporter::import(GltfImportTask {
                    file: model.path.clone(),
                    import: GltfImport::WholeFile,
                });
                for error in &result.errors {
                    log::warn!(
                        "scene editor: failed to import model '{}': {error}",
                        model.path
                    );
                }
                let templates = Arc::new(result.models);
                self.imported_models
                    .insert(model.path.clone(), Arc::clone(&templates));
                templates
            };
            let mut parts = Vec::with_capacity(templates.len());
            for template in templates.iter() {
                let local_transforms = template.transforms.values().copied().collect::<Vec<_>>();
                let (local_min, local_max) = mesh_bounds(&template.mesh.vertices).unwrap_or((
                    Vector3::new(-0.05, -0.05, -0.05),
                    Vector3::new(0.05, 0.05, 0.05),
                ));
                let adopted = find_existing_asset_instances(
                    world,
                    &template.mesh,
                    &local_transforms,
                    &placement,
                    &claimed_entities,
                    &claimed_instances,
                );
                if let Some((entity, instances)) = adopted {
                    for (ulid, _) in &instances {
                        claimed_instances.insert((entity, *ulid));
                    }
                    let part = PreviewAssetPart {
                        entity,
                        owned: false,
                        local_transforms,
                        adopted: instances,
                        local_min,
                        local_max,
                    };
                    parts.push(part);
                    continue;
                }
                let entity = world.spawn_entity();
                claimed_entities.insert(entity);
                let label = model
                    .label
                    .clone()
                    .unwrap_or_else(|| template.label.clone());
                let _ = world.attach_component(
                    &entity,
                    ModelDescriptor {
                        label,
                        mesh: template.mesh.clone(),
                        materials: template.materials.clone(),
                    },
                );
                let part = PreviewAssetPart {
                    entity,
                    owned: true,
                    local_transforms,
                    adopted: Vec::new(),
                    local_min,
                    local_max,
                };
                apply_asset_transform(world, &part, &placement);
                parts.push(part);
            }
            next.push(PreviewAssetModel {
                id,
                path: model.path.clone(),
                transform: model.transform.clone(),
                parts,
            });
        }
        for leftover in previous {
            for part in leftover.parts {
                if part.owned {
                    world.despawn_entity(&part.entity);
                }
            }
        }
        self.preview.asset_models = next;
        let bounds = self.model_pick_bounds();
        world.insert_resource(bounds);
    }

    fn model_pick_bounds(&self) -> SceneModelPickBounds {
        let mut models = Vec::new();
        for entry in &self.preview.asset_models {
            let Some(id) = entry.id.clone() else {
                continue;
            };
            let placement = MathTransform::from(entry.transform.clone());
            let parts = entry
                .parts
                .iter()
                .map(|part| ModelPartPickBounds {
                    local_min: part.local_min,
                    local_max: part.local_max,
                    transforms: part
                        .local_transforms
                        .iter()
                        .map(|local| {
                            MathTransform::from_matrix(placement.to_matrix() * local.to_matrix())
                        })
                        .collect(),
                })
                .collect();
            models.push(ModelPickBounds { id, parts });
        }
        SceneModelPickBounds(models)
    }

    /// Makes the preview camera the active camera again after a host hid it.
    pub fn activate_camera(&self, world: &mut World) {
        if let Some(camera) = self.preview.camera {
            world.insert_resource(ActiveCamera(camera));
        }
    }

    /// Applies orbit or free-flight changes to the preview camera.
    pub fn update_camera(&mut self, world: &mut World) {
        let Some(entity) = self.preview.camera else {
            return;
        };
        let (position, rotation) = self.pose();
        let current = (
            world
                .get_component_store::<Position>()
                .and_then(|store| store.get_component(entity.index).copied()),
            world
                .get_component_store::<Rotation>()
                .and_then(|store| store.get_component(entity.index).copied()),
        );
        if current == (Some(Position(position)), Some(Rotation(rotation))) {
            return;
        }
        let _ = world.attach_component(&entity, Position(position));
        let _ = world.attach_component(&entity, Rotation(rotation));
        let _ = world.attach_component(&entity, CameraDirty(true));
    }

    /// Moves the orbit target to the current outliner selection and frames it.
    ///
    /// In free-flight the camera also flies to the framed position while
    /// keeping its current viewing direction.
    ///
    /// Returns `false` when nothing frameable is selected.
    pub fn focus_selection(&mut self, world: &World) -> bool {
        let Some((position, radius)) = selected_focus(world) else {
            return false;
        };
        self.frame_at(position, radius);
        true
    }

    /// Frames `target` from the current viewing direction.
    fn frame_at(&mut self, target: Point3<f32>, radius: f32) {
        let distance = (radius * 3.0).clamp(1.0, 100.0);
        self.orbit.target = target;
        self.orbit.distance = distance;
        if !self.is_flying() {
            return;
        }
        let mut offset = self.fly.position - target;
        if offset.magnitude2() < 1.0e-8 {
            offset = -self.fly.direction();
        }
        self.fly.position = target + offset.normalize() * distance;
        self.fly.look_at(target, self.controls.pitch_limit);
        self.orbit.yaw = self.fly.yaw;
        self.orbit.pitch = self.fly.pitch;
    }

    /// Applies WASD/QE movement relative to the free-flight view.
    fn fly_move(&mut self, input: &UiInputState, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let forward = self.fly.direction();
        let right = horizontal_right(forward);
        let mut movement = Vector3::new(0.0, 0.0, 0.0);
        if input.key_down(UiKey::Character('w')) {
            movement += forward;
        }
        if input.key_down(UiKey::Character('s')) {
            movement -= forward;
        }
        if input.key_down(UiKey::Character('d')) {
            movement += right;
        }
        if input.key_down(UiKey::Character('a')) {
            movement -= right;
        }
        if input.key_down(UiKey::Character('e')) {
            movement.y += 1.0;
        }
        if input.key_down(UiKey::Character('q')) {
            movement.y -= 1.0;
        }
        if movement.magnitude2() < 1.0e-6 {
            return;
        }
        self.fly.position += movement.normalize() * self.speed(input.modifiers.shift) * dt;
    }

    /// Applies mouse look to the free-flight camera.
    fn fly_look(&mut self, input: &UiInputState) {
        let sensitivity = self.controls.look_sensitivity.max(0.0);
        self.fly.yaw = (self.fly.yaw - input.pointer_delta.x * sensitivity) % std::f32::consts::TAU;
        let limit = self.controls.pitch_limit.abs();
        self.fly.pitch =
            (self.fly.pitch + input.pointer_delta.y * sensitivity).clamp(-limit, limit);
    }

    /// Movement speed in world units per second.
    fn speed(&self, boost: bool) -> f32 {
        let multiplier = if boost {
            self.controls.boost_multiplier.max(1.0)
        } else {
            1.0
        };
        self.controls.move_speed.max(0.0) * multiplier
    }

    /// Pans the orbit target in the camera plane.
    fn pan(&mut self, dx: f32, dy: f32) {
        let position = self.orbit.position();
        let forward = (self.orbit.target - position).normalize();
        let right = horizontal_right(forward);
        let up = right.cross(forward).normalize();
        let scale = self.orbit.distance * 0.0015;
        self.orbit.target += (-right * dx + up * dy) * scale;
    }

    /// Removes scene geometry while keeping the editor camera alive.
    ///
    /// Used by hosts that show a non-scene document in the same viewport.
    pub fn hide_content(&mut self, world: &mut World) {
        self.exit_free_flight(world);
        self.despawn_models(world);
        self.despawn_lights(world);
        self.revision = u64::MAX;
    }

    /// Removes every preview entity, including the camera.
    pub fn clear(&mut self, world: &mut World) {
        self.hide_content(world);
        if let Some(camera) = self.preview.camera.take() {
            world.despawn_entity(&camera);
        }
    }

    fn despawn_models(&mut self, world: &mut World) {
        for model in self.preview.models.drain(..) {
            if model.owned {
                world.despawn_entity(&model.entity);
            }
        }
        for model in self.preview.asset_models.drain(..) {
            for part in model.parts {
                if part.owned {
                    world.despawn_entity(&part.entity);
                }
            }
        }
        world.insert_resource(SceneModelPickBounds::default());
    }

    fn despawn_lights(&mut self, world: &mut World) {
        for (_, entity) in self.preview.lights.drain(..) {
            world.despawn_entity(&entity);
        }
    }

    fn start_scene_drag(&mut self, world: &mut World, id: &str, input: &UiInputState) {
        let Some(viewport) = world
            .get_resource::<UiViewportRect>()
            .and_then(|viewport| viewport.rect())
        else {
            return;
        };
        let Some(base) = selected_transform(world, id) else {
            return;
        };
        let Some((origin, direction)) = viewport_ray(world, &viewport, input.pointer) else {
            return;
        };
        let (_, rotation) = self.pose();
        let forward = (rotation * Vector3::unit_x()).normalize();
        let plane_normal = -forward;
        let plane_point = Point3::new(base.position.x, base.position.y, base.position.z);
        let hit = ray_plane(origin, direction, plane_point, plane_normal).unwrap_or(plane_point);
        let mode = if input.modifiers.ctrl {
            SceneDragMode::Rotate
        } else if input.modifiers.shift {
            SceneDragMode::Scale
        } else {
            SceneDragMode::Move
        };
        let grab_offset = Vector3::new(
            plane_point.x - hit.x,
            plane_point.y - hit.y,
            plane_point.z - hit.z,
        );
        self.scene_drag = Some(SceneDrag {
            id: id.to_string(),
            mode,
            start_pointer: input.pointer,
            plane_normal,
            plane_point,
            grab_offset,
            base_rotation: base.rotation,
            base_scale: base.scale,
            moved: false,
        });
        self.press_start = None;
        self.pan_drag = None;
    }

    fn update_scene_drag(
        &mut self,
        world: &mut World,
        viewport: &UiRect,
        input: &UiInputState,
    ) -> bool {
        let Some(drag) = self.scene_drag.as_mut() else {
            return false;
        };
        let dx = input.pointer.x - drag.start_pointer.x;
        let dy = input.pointer.y - drag.start_pointer.y;
        if !drag.moved && dx * dx + dy * dy < 4.0 {
            return false;
        }
        drag.moved = true;
        let mode = drag.mode;
        match mode {
            SceneDragMode::Move => {
                let Some((origin, direction)) = viewport_ray(world, viewport, input.pointer) else {
                    return false;
                };
                let Some(hit) = ray_plane(origin, direction, drag.plane_point, drag.plane_normal)
                else {
                    return false;
                };
                let position = Point3::new(
                    hit.x + drag.grab_offset.x,
                    hit.y + drag.grab_offset.y,
                    hit.z + drag.grab_offset.z,
                );
                apply_scene_drag_move(world, drag, position)
            }
            SceneDragMode::Rotate => {
                let angle = dx * 0.01;
                let delta = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(angle));
                let rotation = (delta * drag.base_rotation).normalize();
                apply_scene_drag_rotation(world, drag, rotation)
            }
            SceneDragMode::Scale => {
                let factor = ((dx - dy) * 0.005).exp().clamp(0.05, 20.0);
                let scale = Vector3::new(
                    (drag.base_scale.x.abs() * factor).max(0.01),
                    (drag.base_scale.y.abs() * factor).max(0.01),
                    (drag.base_scale.z.abs() * factor).max(0.01),
                );
                apply_scene_drag_scale(world, drag, scale)
            }
        }
    }

    /// Handles zoom, orbit, free-flight, and picking for the viewport.
    ///
    /// In orbit mode a click selects and a left-button drag pans; a
    /// right-button drag orbits. In free-flight mode WASD moves, Q/E descend
    /// and rise, Shift boosts, and the mouse looks while the viewport owns the
    /// pointer. `G` toggles the modes and `Esc` leaves free-flight.
    pub fn handle_input(
        &mut self,
        world: &mut World,
        input: &UiInputState,
    ) -> Option<ViewportPick> {
        let viewport = world
            .get_resource::<UiViewportRect>()
            .map(|viewport| *viewport)
            .unwrap_or_default()
            .rect();
        let Some(viewport) = viewport else {
            self.press_start = None;
            self.pan_drag = None;
            self.orbit_drag = None;
            self.scene_drag = None;
            return None;
        };
        let over_window = ignit_ui::window_at(world, input.pointer).is_some();
        let inside = viewport.contains(input.pointer) && !over_window;
        let text_input = world
            .get_resource::<UiInputCapture>()
            .is_some_and(|capture| capture.text);

        // Edge-detect the toggle against the held set so key auto-repeat cannot
        // flip the mode back and forth while G is held.
        let toggle_held = !text_input && input.key_down(UiKey::Character('g'));
        if toggle_held && !self.fly_toggle_held && (self.is_flying() || inside) {
            self.toggle_camera_mode(world);
        }
        self.fly_toggle_held = toggle_held;

        if self.is_flying() {
            if input.key_pressed(UiKey::Escape) {
                self.exit_free_flight(world);
                return None;
            }
            if input.wheel.y.abs() > 0.01 && (inside || self.owns_pointer(world)) {
                // Scrolling up speeds the fly camera up, scrolling down slows
                // it down. Positive wheel is scroll-down on winit platforms.
                let step = self.controls.speed_step.max(1.01);
                let factor = if input.wheel.y > 0.0 {
                    1.0 / step
                } else {
                    step
                };
                self.controls.move_speed = (self.controls.move_speed * factor).clamp(0.25, 200.0);
            }
            let dt = world
                .get_resource::<DeltaTime>()
                .map(|time| (time.0 as f32).clamp(0.0, 0.1))
                .unwrap_or(0.0);
            if !text_input && (inside || self.owns_pointer(world)) {
                self.fly_move(input, dt);
            }
            let looking = self.owns_pointer(world) || (inside && input.secondary_down);
            if looking {
                if !self.fly_look_active {
                    // Skip the activation frame so a pointer jump from a grab
                    // or a button press cannot snap the view.
                    self.fly_look_active = true;
                    self.fly_look_skip = true;
                }
                if self.fly_look_skip {
                    self.fly_look_skip = false;
                } else {
                    self.fly_look(input);
                }
            } else {
                self.fly_look_active = false;
            }
            if input.primary_pressed && inside && !self.owns_pointer(world) {
                if let Some(id) = pick_entity(world, &viewport, input.pointer) {
                    select_id(world, &id);
                    self.start_scene_drag(world, &id, input);
                } else {
                    self.press_start = Some(input.pointer);
                }
            }
            if input.primary_down && self.scene_drag.is_some() {
                let moved = self.update_scene_drag(world, &viewport, input);
                let _ = moved;
            }
            if input.primary_released {
                if let Some(drag) = self.scene_drag.take() {
                    commit_scene_drag(world, &drag);
                    return Some(ViewportPick::Entity(drag.id));
                }
                let click = self.press_start.take();
                if let Some(point) = click {
                    return Some(select_at(world, &viewport, point));
                }
            }
            if input.secondary_released {
                self.fly_look_active = false;
            }
            return None;
        }

        if input.wheel.y.abs() > 0.01 && inside {
            // Positive wheel is scroll-down on the platforms winit reports,
            // so scrolling down zooms out.
            self.orbit.distance = (self.orbit.distance
                * if input.wheel.y > 0.0 { 1.1 } else { 0.9 })
            .clamp(0.5, 200.0);
        }
        if input.primary_pressed && inside {
            if let Some(id) = pick_entity(world, &viewport, input.pointer) {
                select_id(world, &id);
                self.start_scene_drag(world, &id, input);
            } else {
                self.press_start = Some(input.pointer);
            }
        }
        if input.secondary_pressed && inside {
            self.orbit_drag = Some(input.pointer);
        }
        if input.primary_down {
            if self.scene_drag.is_some() {
                self.update_scene_drag(world, &viewport, input);
            } else {
                if let Some(start) = self.press_start {
                    let dx = input.pointer.x - start.x;
                    let dy = input.pointer.y - start.y;
                    if dx * dx + dy * dy > 9.0 {
                        self.press_start = None;
                        self.pan_drag = Some(start);
                    }
                }
                if let Some(last) = self.pan_drag {
                    self.pan(input.pointer.x - last.x, input.pointer.y - last.y);
                    self.pan_drag = Some(input.pointer);
                }
            }
        }
        if input.secondary_down
            && let Some(last) = self.orbit_drag
        {
            let dx = input.pointer.x - last.x;
            let dy = input.pointer.y - last.y;
            self.orbit.yaw = (self.orbit.yaw - dx * 0.01) % std::f32::consts::TAU;
            self.orbit.pitch = (self.orbit.pitch + dy * 0.01).clamp(-1.4, 1.4);
            self.orbit_drag = Some(input.pointer);
        }
        if input.primary_released {
            if let Some(drag) = self.scene_drag.take() {
                commit_scene_drag(world, &drag);
                self.press_start = None;
                self.pan_drag = None;
                return Some(ViewportPick::Entity(drag.id));
            }
            let click = self.press_start.take();
            self.pan_drag = None;
            if let Some(point) = click {
                return Some(select_at(world, &viewport, point));
            }
        }
        if input.secondary_released {
            self.orbit_drag = None;
        }
        None
    }

    /// Projects the selected entity or light into the viewport marker.
    pub fn update_marker(&self, world: &mut World, marker_id: &str) {
        let Some(handle) = UiHandle::find(world, &UiId::from(marker_id)) else {
            return;
        };
        let Some(position) = selected_position(world) else {
            set_marker_visible(world, &handle, false);
            return;
        };
        let viewport = world
            .get_resource::<UiViewportRect>()
            .map(|viewport| *viewport)
            .unwrap_or_default()
            .rect();
        let Some(viewport) = viewport else {
            set_marker_visible(world, &handle, false);
            return;
        };
        let floating = world
            .get_resource::<UiDockState>()
            .is_some_and(|dock| dock.viewport_floating());
        let parent = if floating {
            Some(UiId::from(FLOATING_VIEWPORT_BODY))
        } else {
            world
                .get_resource::<UiDockState>()
                .and_then(|dock| dock.host.clone())
        };
        if let Some(parent) = parent {
            ignit_ui::reparent(world, &handle.id, &parent);
        }
        let Some(camera) = ({
            world.get_resource::<ActiveCamera>().and_then(|active| {
                let store = world.get_resource::<CameraStore>()?;
                store.get(active.0.index).cloned()
            })
        }) else {
            set_marker_visible(world, &handle, false);
            return;
        };
        let camera = camera.read().ok();
        let Some(camera) = camera else {
            set_marker_visible(world, &handle, false);
            return;
        };
        let clip = *camera.perspective_view_projection_matrix()
            * Vector4::new(position.x, position.y, position.z, 1.0);
        if clip.w <= 0.0 {
            set_marker_visible(world, &handle, false);
            return;
        }
        let ndc = Vector3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
        let mut x = viewport.x + (ndc.x * 0.5 + 0.5) * viewport.width;
        let mut y = viewport.y + (0.5 - ndc.y * 0.5) * viewport.height;
        if floating {
            x -= viewport.x;
            y -= viewport.y;
        }
        let target = UiLayout::default()
            .absolute()
            .inset(UiEdges {
                left: UiDimension::Length(x - 9.0),
                right: UiDimension::Auto,
                top: UiDimension::Length(y - 9.0),
                bottom: UiDimension::Auto,
            })
            .size(18.0, 18.0);
        handle.set_layout(world, target);
        set_marker_visible(world, &handle, true);
    }
}

fn update_preview_instance(world: &mut World, entity: Entity, transform: ignit_math::Transform) {
    let mut instances = ModelInstances::new();
    instances.add_instance(transform);
    let _ = world.attach_component(&entity, instances);
    let _ = world.attach_component(&entity, ModelDirty(true));
}

fn find_existing_model(
    world: &World,
    mesh: &std::sync::Arc<ignit_mesh::MeshDescriptor>,
    material: &std::sync::Arc<ignit_material_shader::MaterialShaderDescriptor>,
    transform: &ignit_math::Transform,
    claimed: &HashSet<Entity>,
) -> Option<Entity> {
    let descriptors = world.get_component_store::<ModelDescriptor>()?;
    let instances = world.get_component_store::<ModelInstances>()?;
    for entity in world.entities() {
        if claimed.contains(&entity) {
            continue;
        }
        let Some(descriptor) = descriptors.get_component(entity.index) else {
            continue;
        };
        if descriptor.mesh.as_ref() != mesh.as_ref() {
            continue;
        }
        let _ = material;
        let Some(instances) = instances.get_component(entity.index) else {
            continue;
        };
        if instances
            .0
            .values()
            .any(|instance| transforms_match(instance, transform))
        {
            return Some(entity);
        }
    }
    None
}

fn transforms_match(a: &ignit_math::Transform, b: &ignit_math::Transform) -> bool {
    let a = a.to_matrix();
    let b = b.to_matrix();
    let close = |x: cgmath::Vector4<f32>, y: cgmath::Vector4<f32>| {
        (x.x - y.x).abs() < 1.0e-4
            && (x.y - y.y).abs() < 1.0e-4
            && (x.z - y.z).abs() < 1.0e-4
            && (x.w - y.w).abs() < 1.0e-4
    };
    close(a.x, b.x) && close(a.y, b.y) && close(a.z, b.z) && close(a.w, b.w)
}

fn select_at(world: &mut World, viewport: &UiRect, point: UiPoint) -> ViewportPick {
    match pick_entity(world, viewport, point) {
        Some(id) => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.select_one(id.clone());
            }
            ViewportPick::Entity(id)
        }
        None => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.select(ignit_editor::Selection::none());
            }
            ViewportPick::Empty
        }
    }
}

#[derive(Clone, Copy)]
struct SelectedTransform {
    position: Vector3<f32>,
    rotation: Quaternion<f32>,
    scale: Vector3<f32>,
}

fn selected_transform(world: &World, id: &str) -> Option<SelectedTransform> {
    let shell = world.get_resource::<EditorShell>()?;
    if shell.selection().primary() != Some(id) {
        return None;
    }
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    let t = if let Some(index) = document.selected_entity() {
        &document.entity(index)?.transform
    } else {
        let index = document.selected_model()?;
        &document.scene().models.get(index)?.transform
    };
    Some(SelectedTransform {
        position: Vector3::new(t.position[0], t.position[1], t.position[2]),
        rotation: Quaternion::new(t.rotation[0], t.rotation[1], t.rotation[2], t.rotation[3]),
        scale: Vector3::new(t.scale[0], t.scale[1], t.scale[2]),
    })
}

fn apply_scene_drag_move(world: &mut World, _drag: &SceneDrag, position: Point3<f32>) -> bool {
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return false;
    };
    let values = [
        ("scene.position.x", position.x),
        ("scene.position.y", position.y),
        ("scene.position.z", position.z),
    ];
    let mut changed = false;
    for (property, value) in values {
        if shell
            .set_property_live(property, ignit_editor::PropertyValue::Number(value as f64))
            .is_ok()
        {
            changed = true;
        }
    }
    changed
}

fn apply_scene_drag_rotation(
    world: &mut World,
    _drag: &SceneDrag,
    rotation: Quaternion<f32>,
) -> bool {
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return false;
    };
    let values = [
        ("scene.rotation.x", rotation.v.x),
        ("scene.rotation.y", rotation.v.y),
        ("scene.rotation.z", rotation.v.z),
        ("scene.rotation.w", rotation.s),
    ];
    let mut changed = false;
    for (property, value) in values {
        if shell
            .set_property_live(property, ignit_editor::PropertyValue::Number(value as f64))
            .is_ok()
        {
            changed = true;
        }
    }
    changed
}

fn apply_scene_drag_scale(world: &mut World, _drag: &SceneDrag, scale: Vector3<f32>) -> bool {
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return false;
    };
    let values = [
        ("scene.scale.x", scale.x),
        ("scene.scale.y", scale.y),
        ("scene.scale.z", scale.z),
    ];
    let mut changed = false;
    for (property, value) in values {
        if shell
            .set_property_live(property, ignit_editor::PropertyValue::Number(value as f64))
            .is_ok()
        {
            changed = true;
        }
    }
    changed
}

fn commit_scene_drag(world: &mut World, drag: &SceneDrag) {
    if !drag.moved {
        return;
    }
    let label = match drag.mode {
        SceneDragMode::Move => "Move object",
        SceneDragMode::Rotate => "Rotate object",
        SceneDragMode::Scale => "Scale object",
    };
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.commit_pending(label);
    }
}

fn ray_plane(
    origin: Point3<f32>,
    direction: Vector3<f32>,
    plane_point: Point3<f32>,
    plane_normal: Vector3<f32>,
) -> Option<Point3<f32>> {
    let denom = plane_normal.dot(direction);
    if denom.abs() < 1.0e-6 {
        return None;
    }
    let offset = plane_point - origin;
    let t = plane_normal.dot(Vector3::new(offset.x, offset.y, offset.z)) / denom;
    Some(origin + direction * t)
}

fn select_id(world: &mut World, id: &str) {
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.select_one(id.to_string());
    }
}

/// Horizontal right vector for a view direction.
///
/// Falls back to world `+Z` when looking straight up or down, where the
/// cross product degenerates.
fn horizontal_right(forward: Vector3<f32>) -> Vector3<f32> {
    let right = forward.cross(Vector3::unit_y());
    if right.magnitude2() < 1.0e-6 {
        Vector3::unit_z()
    } else {
        right.normalize()
    }
}

/// Requests a cursor grab through the engine events and keeps the resource in
/// sync when the host owns one.
fn set_cursor_grabbed(world: &mut World, grabbed: bool) {
    if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
        state.0 = grabbed;
    }
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.push(EngineEvent::CursorGrabbed(grabbed));
        events.push(EngineEvent::CursorVisible(!grabbed));
    }
}

/// Builds a roll-free camera rotation for `direction`.
///
/// The engine camera uses local `+X` as forward, `+Y` as up, and `+Z` as right
/// (`compute_view_projection_matrix_from_rotation`). Building the basis from a
/// world-up vector keeps the horizon level, unlike a shortest-arc rotation.
fn look_rotation(direction: Vector3<f32>) -> cgmath::Quaternion<f32> {
    let forward = direction.normalize();
    let right = horizontal_right(forward);
    let up = right.cross(forward).normalize();
    cgmath::Quaternion::from(cgmath::Matrix3::from_cols(forward, up, right))
}

fn viewport_ray(
    world: &World,
    viewport: &UiRect,
    pointer: UiPoint,
) -> Option<(Point3<f32>, Vector3<f32>)> {
    let camera = {
        let active = world.get_resource::<ActiveCamera>()?;
        let store = world.get_resource::<CameraStore>()?;
        store.get(active.0.index)?.clone()
    };
    let camera = camera.read().ok()?;
    let inverse = camera
        .perspective_view_projection_matrix()
        .invert()
        .unwrap_or(Matrix4::from_scale(1.0));
    let x = ((pointer.x - viewport.x) / viewport.width.max(1.0)) * 2.0 - 1.0;
    let y = 1.0 - ((pointer.y - viewport.y) / viewport.height.max(1.0)) * 2.0;
    let near = inverse * Vector4::new(x, y, 0.0, 1.0);
    let far = inverse * Vector4::new(x, y, 1.0, 1.0);
    let near = near / near.w;
    let far = far / far.w;
    let origin = camera.position();
    let direction =
        (Point3::new(far.x, far.y, far.z) - Point3::new(near.x, near.y, near.z)).normalize();
    Some((origin, direction))
}

fn pick_entity(world: &World, viewport: &UiRect, pointer: UiPoint) -> Option<String> {
    let (origin, direction) = viewport_ray(world, viewport, pointer)?;
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    let mut best = None;
    for (index, entity) in document.scene().entities.iter().enumerate() {
        let position = Point3::new(
            entity.transform.position[0],
            entity.transform.position[1],
            entity.transform.position[2],
        );
        let rotation = cgmath::Quaternion::new(
            entity.transform.rotation[3],
            entity.transform.rotation[0],
            entity.transform.rotation[1],
            entity.transform.rotation[2],
        );
        let scale = Vector3::new(
            entity.transform.scale[0].abs().max(1.0e-4),
            entity.transform.scale[1].abs().max(1.0e-4),
            entity.transform.scale[2].abs().max(1.0e-4),
        );
        let inverse = rotation.conjugate();
        let local_origin = inverse * (origin - position);
        let local_direction = inverse * direction;
        let local_origin = Vector3::new(
            local_origin.x / scale.x,
            local_origin.y / scale.y,
            local_origin.z / scale.z,
        );
        let local_direction = Vector3::new(
            local_direction.x / scale.x,
            local_direction.y / scale.y,
            local_direction.z / scale.z,
        );
        let half = shape_extents(&entity.shape);
        if let Some(along) = ray_aabb(local_origin, local_direction, -half, half)
            && best
                .as_ref()
                .is_none_or(|(best_along, _)| along < *best_along)
        {
            best = Some((
                along,
                entity
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("entity_{index}")),
            ));
        }
    }
    if let Some(bounds) = world.get_resource::<SceneModelPickBounds>()
        && let Some((along, id)) = pick_model_bounds(&bounds, origin, direction)
        && best
            .as_ref()
            .is_none_or(|(best_along, _)| along < *best_along)
    {
        best = Some((along, id));
    }
    best.map(|(_, id)| id)
}

fn pick_model_bounds(
    bounds: &SceneModelPickBounds,
    origin: Point3<f32>,
    direction: Vector3<f32>,
) -> Option<(f32, String)> {
    let mut best: Option<(f32, String)> = None;
    for model in &bounds.0 {
        for part in &model.parts {
            for transform in &part.transforms {
                let scale = Vector3::new(
                    transform.scale.x.abs().max(1.0e-4),
                    transform.scale.y.abs().max(1.0e-4),
                    transform.scale.z.abs().max(1.0e-4),
                );
                let inverse = transform.rotation.conjugate();
                let offset = origin
                    - Point3::new(
                        transform.position.x,
                        transform.position.y,
                        transform.position.z,
                    );
                let local_origin = inverse * Vector3::new(offset.x, offset.y, offset.z);
                let local_direction = inverse * direction;
                let local_origin = Vector3::new(
                    local_origin.x / scale.x,
                    local_origin.y / scale.y,
                    local_origin.z / scale.z,
                );
                let local_direction = Vector3::new(
                    local_direction.x / scale.x,
                    local_direction.y / scale.y,
                    local_direction.z / scale.z,
                );
                if let Some(along) = ray_aabb(
                    local_origin,
                    local_direction,
                    part.local_min,
                    part.local_max,
                ) && best
                    .as_ref()
                    .is_none_or(|(best_along, _)| along < *best_along)
                {
                    best = Some((along, model.id.clone()));
                }
            }
        }
    }
    best
}

fn apply_asset_transform(world: &mut World, part: &PreviewAssetPart, placement: &MathTransform) {
    if part.owned {
        let mut instances = ModelInstances::new();
        for local in &part.local_transforms {
            let transform = MathTransform::from_matrix(placement.to_matrix() * local.to_matrix());
            instances.add_instance(transform);
        }
        let _ = world.attach_component(&part.entity, instances);
    } else if !part.adopted.is_empty() {
        let Some(mut instances) = world
            .get_component_store::<ModelInstances>()
            .and_then(|store| store.get_component(part.entity.index).cloned())
        else {
            return;
        };
        for (ulid, local) in &part.adopted {
            let transform = MathTransform::from_matrix(placement.to_matrix() * local.to_matrix());
            instances.0.insert(*ulid, transform);
        }
        let _ = world.attach_component(&part.entity, instances);
    } else {
        return;
    }
    let _ = world.attach_component(&part.entity, ModelDirty(true));
}

fn find_existing_asset_instances(
    world: &World,
    mesh: &Arc<ignit_mesh::MeshDescriptor>,
    local_transforms: &[MathTransform],
    placement: &MathTransform,
    claimed_entities: &HashSet<Entity>,
    claimed_instances: &HashSet<(Entity, ulid::Ulid)>,
) -> Option<(Entity, Vec<(ulid::Ulid, MathTransform)>)> {
    if local_transforms.is_empty() {
        return None;
    }
    let descriptors = world.get_component_store::<ModelDescriptor>()?;
    let instances = world.get_component_store::<ModelInstances>()?;
    for entity in world.entities() {
        if claimed_entities.contains(&entity) {
            continue;
        }
        let Some(descriptor) = descriptors.get_component(entity.index) else {
            continue;
        };
        if descriptor.mesh.as_ref() != mesh.as_ref() {
            continue;
        }
        let Some(instances) = instances.get_component(entity.index) else {
            continue;
        };
        let mut matched = Vec::with_capacity(local_transforms.len());
        let mut okay = true;
        for local in local_transforms {
            let expected = MathTransform::from_matrix(placement.to_matrix() * local.to_matrix());
            let found = instances.0.iter().find(|(ulid, transform)| {
                !claimed_instances.contains(&(entity, **ulid))
                    && transforms_match(transform, &expected)
            });
            if let Some((ulid, _)) = found {
                matched.push((*ulid, *local));
            } else {
                okay = false;
                break;
            }
        }
        if okay {
            return Some((entity, matched));
        }
    }
    None
}

fn mesh_bounds(vertices: &[ignit_vertex::Vertex]) -> Option<(Vector3<f32>, Vector3<f32>)> {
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

/// Half-extents of the shape's local bounding box.
fn shape_extents(shape: &SceneShape) -> Vector3<f32> {
    const THIN: f32 = 0.01;
    match shape {
        SceneShape::Plane { size, .. } => Vector3::new(size[0] * 0.5, THIN, size[1] * 0.5),
        SceneShape::Box { size } => Vector3::new(size[0] * 0.5, size[1] * 0.5, size[2] * 0.5),
        SceneShape::UvSphere { radius, .. } | SceneShape::Icosphere { radius, .. } => {
            Vector3::new(*radius, *radius, *radius)
        }
        SceneShape::Cylinder { radius, height, .. } | SceneShape::Cone { radius, height, .. } => {
            Vector3::new(*radius, height * 0.5, *radius)
        }
        SceneShape::Torus {
            major_radius,
            minor_radius,
            ..
        } => {
            let radius = *major_radius + *minor_radius;
            Vector3::new(radius, *minor_radius, radius)
        }
        SceneShape::Capsule { radius, height, .. } => {
            Vector3::new(*radius, height * 0.5 + *radius, *radius)
        }
        SceneShape::Disk { radius, .. } => Vector3::new(*radius, THIN, *radius),
        SceneShape::Terrain {
            width,
            depth,
            height,
            ..
        } => Vector3::new(width * 0.5, height * 0.5, depth * 0.5),
        SceneShape::Grid { width, depth, .. } => Vector3::new(width * 0.5, THIN, depth * 0.5),
    }
}

/// Slab test in the entity's local space. Returns the ray parameter.
fn ray_aabb(
    origin: Vector3<f32>,
    direction: Vector3<f32>,
    min: Vector3<f32>,
    max: Vector3<f32>,
) -> Option<f32> {
    let mut t_min = f32::NEG_INFINITY;
    let mut t_max = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = direction[axis];
        if d.abs() < 1.0e-8 {
            if o < min[axis] || o > max[axis] {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut t1 = (min[axis] - o) * inv;
        let mut t2 = (max[axis] - o) * inv;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
        }
        t_min = t_min.max(t1);
        t_max = t_max.min(t2);
        if t_min > t_max {
            return None;
        }
    }
    (t_max >= 0.0).then_some(t_min.max(0.0))
}

fn shape_radius(shape: &SceneShape) -> f32 {
    match shape {
        SceneShape::Plane { size, .. } => size[0].max(size[1]) * 0.5,
        SceneShape::Box { size } => Vector3::new(size[0], size[1], size[2]).magnitude() * 0.5,
        SceneShape::UvSphere { radius, .. }
        | SceneShape::Icosphere { radius, .. }
        | SceneShape::Cylinder { radius, .. }
        | SceneShape::Cone { radius, .. }
        | SceneShape::Capsule { radius, .. }
        | SceneShape::Disk { radius, .. } => *radius,
        SceneShape::Torus {
            major_radius,
            minor_radius,
            ..
        } => *major_radius + *minor_radius,
        SceneShape::Terrain {
            width,
            depth,
            height,
            ..
        } => (*width).max(*depth).max(*height) * 0.5,
        SceneShape::Grid { width, depth, .. } => (*width).max(*depth) * 0.5,
    }
}

fn selected_focus(world: &World) -> Option<(Point3<f32>, f32)> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    shell.selection().primary()?;
    if let Some(index) = document.selected_entity() {
        let entity = document.entity(index)?;
        let radius = shape_radius(&entity.shape)
            * entity
                .transform
                .scale
                .iter()
                .copied()
                .fold(1.0_f32, f32::max);
        return Some((
            Point3::new(
                entity.transform.position[0],
                entity.transform.position[1],
                entity.transform.position[2],
            ),
            radius.max(0.25),
        ));
    }
    if let Some(index) = document.selected_model() {
        let model = &document.scene().models[index];
        if let Some((center, radius)) = model_focus(world, model.id.as_deref()) {
            return Some((center, radius.max(0.25)));
        }
        return Some((
            Point3::new(
                model.transform.position[0],
                model.transform.position[1],
                model.transform.position[2],
            ),
            1.0,
        ));
    }
    if let Some(index) = document.selected_light() {
        let light = &document.scene().lights[index];
        return Some((
            Point3::new(light.position[0], light.position[1], light.position[2]),
            1.0,
        ));
    }
    None
}

fn selected_position(world: &World) -> Option<Point3<f32>> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    shell.selection().primary()?;
    if let Some(index) = document.selected_entity() {
        let entity = document.entity(index)?;
        return Some(Point3::new(
            entity.transform.position[0],
            entity.transform.position[1],
            entity.transform.position[2],
        ));
    }
    if let Some(index) = document.selected_model() {
        let model = &document.scene().models[index];
        if let Some((center, _)) = model_focus(world, model.id.as_deref()) {
            return Some(center);
        }
        return Some(Point3::new(
            model.transform.position[0],
            model.transform.position[1],
            model.transform.position[2],
        ));
    }
    if let Some(index) = document.selected_light() {
        let light = &document.scene().lights[index];
        return Some(Point3::new(
            light.position[0],
            light.position[1],
            light.position[2],
        ));
    }
    None
}

fn model_focus(world: &World, id: Option<&str>) -> Option<(Point3<f32>, f32)> {
    let id = id?;
    let bounds = world.get_resource::<SceneModelPickBounds>()?;
    let model = bounds.0.iter().find(|model| model.id == id)?;
    let mut min = Point3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut max = Point3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut any = false;
    for part in &model.parts {
        let corners = [
            Vector3::new(part.local_min.x, part.local_min.y, part.local_min.z),
            Vector3::new(part.local_max.x, part.local_min.y, part.local_min.z),
            Vector3::new(part.local_min.x, part.local_max.y, part.local_min.z),
            Vector3::new(part.local_max.x, part.local_max.y, part.local_min.z),
            Vector3::new(part.local_min.x, part.local_min.y, part.local_max.z),
            Vector3::new(part.local_max.x, part.local_min.y, part.local_max.z),
            Vector3::new(part.local_min.x, part.local_max.y, part.local_max.z),
            Vector3::new(part.local_max.x, part.local_max.y, part.local_max.z),
        ];
        for transform in &part.transforms {
            for corner in corners {
                let world =
                    transform.position + transform.rotation * scaled(corner, transform.scale);
                min.x = min.x.min(world.x);
                min.y = min.y.min(world.y);
                min.z = min.z.min(world.z);
                max.x = max.x.max(world.x);
                max.y = max.y.max(world.y);
                max.z = max.z.max(world.z);
                any = true;
            }
        }
    }
    any.then(|| {
        let center = Point3::new(
            (min.x + max.x) * 0.5,
            (min.y + max.y) * 0.5,
            (min.z + max.z) * 0.5,
        );
        let radius = (max - min).magnitude() * 0.5;
        (center, radius)
    })
}

fn scaled(vector: Vector3<f32>, scale: Vector3<f32>) -> Vector3<f32> {
    Vector3::new(vector.x * scale.x, vector.y * scale.y, vector.z * scale.z)
}

fn set_marker_visible(world: &mut World, handle: &UiHandle, visible: bool) {
    let current = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(handle.entity.index)
            .and_then(|style| style.visible)
    });
    if current != Some(visible) {
        handle.set_visible(world, visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_procgeo::scene::{EntityDescriptor, SceneBuilder, SceneShape, TransformDef};

    #[test]
    fn look_rotation_keeps_the_horizon_level() {
        let direction = Vector3::new(1.0, -0.4, 0.6).normalize();
        let rotation = look_rotation(direction);
        let forward = rotation * Vector3::unit_x();
        let up = rotation * Vector3::unit_y();
        let right = rotation * Vector3::unit_z();
        assert!((forward - direction).magnitude() < 1.0e-4);
        assert!(up.y > 0.8);
        assert!(right.y.abs() < 1.0e-4);
    }

    #[test]
    fn orbit_default_faces_the_target() {
        let orbit = OrbitCamera::default();
        let position = orbit.position();
        let direction = (orbit.target - position).normalize();
        let rotation = look_rotation(direction);
        let forward = rotation * Vector3::unit_x();
        assert!((forward - direction).magnitude() < 1.0e-4);
    }

    fn viewport_world() -> World {
        world_with_rect(UiRect::new(0.0, 0.0, 800.0, 600.0))
    }

    fn world_with_rect(rect: UiRect) -> World {
        let mut world = World::new();
        world.insert_resource(UiViewportRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            valid: true,
        });
        world.insert_resource(DeltaTime(0.1));
        world
    }

    fn fly_viewport(world: &mut World) -> SceneViewport {
        let mut viewport = SceneViewport::default();
        viewport.set_camera_mode(world, ViewportCameraMode::Fly);
        viewport.fly = FlyCamera {
            position: Point3::new(0.0, 2.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
        };
        viewport
    }

    fn viewport_input(pointer: UiPoint) -> UiInputState {
        UiInputState {
            pointer,
            ..Default::default()
        }
    }

    #[test]
    fn toggling_the_mode_keeps_the_camera_pose() {
        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let (start, start_rotation) = viewport.pose();

        viewport.toggle_camera_mode(&mut world);
        assert!(viewport.is_flying());
        let (flying, flying_rotation) = viewport.pose();
        assert!((flying - start).magnitude() < 1.0e-4);
        assert!(
            (flying_rotation * Vector3::unit_x() - start_rotation * Vector3::unit_x()).magnitude()
                < 1.0e-4
        );

        viewport.toggle_camera_mode(&mut world);
        assert!(!viewport.is_flying());
        let (orbit, orbit_rotation) = viewport.pose();
        assert!((orbit - start).magnitude() < 1.0e-4);
        assert!(
            (orbit_rotation * Vector3::unit_x() - start_rotation * Vector3::unit_x()).magnitude()
                < 1.0e-4
        );
    }

    #[test]
    fn g_toggles_once_per_press_and_ignores_outside_hovers() {
        let mut world = world_with_rect(UiRect::new(100.0, 100.0, 400.0, 300.0));
        let mut viewport = SceneViewport::default();
        let outside = viewport_input(UiPoint::new(10.0, 10.0));

        let mut held = outside.clone();
        held.keys_down = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &held);
        assert!(!viewport.is_flying(), "outside hover must not enter fly");

        // Release outside before pressing again inside the viewport.
        viewport.handle_input(&mut world, &outside);
        let inside = viewport_input(UiPoint::new(300.0, 250.0));
        let mut held = inside.clone();
        held.keys_down = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &held);
        assert!(viewport.is_flying());

        // Auto-repeat from the same held key must not toggle back.
        viewport.handle_input(&mut world, &held);
        assert!(viewport.is_flying());

        viewport.handle_input(&mut world, &inside);
        let mut held = inside;
        held.keys_down = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &held);
        assert!(!viewport.is_flying());
    }

    #[test]
    fn wasd_moves_along_the_view_and_shift_boosts() {
        let mut world = viewport_world();
        let mut viewport = fly_viewport(&mut world);
        let start = viewport.fly.position;

        let mut input = viewport_input(UiPoint::new(400.0, 300.0));
        input.keys_down = vec![UiKey::Character('w')];
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.position.z - (start.z - 0.6)).abs() < 1.0e-4);
        assert!((viewport.fly.position.x - start.x).abs() < 1.0e-4);
        assert!((viewport.fly.position.y - start.y).abs() < 1.0e-4);

        let after_walk = viewport.fly.position;
        input.modifiers.shift = true;
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.position.z - (after_walk.z - 1.8)).abs() < 1.0e-4);

        let after_boost = viewport.fly.position;
        input.keys_down = vec![UiKey::Character('d')];
        input.modifiers.shift = false;
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.position.x - (after_boost.x + 0.6)).abs() < 1.0e-4);

        let after_strafe = viewport.fly.position;
        input.keys_down = vec![UiKey::Character('e')];
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.position.y - (after_strafe.y + 0.6)).abs() < 1.0e-4);
    }

    #[test]
    fn mouse_look_rotates_the_free_camera() {
        let mut world = viewport_world();
        let mut viewport = fly_viewport(&mut world);
        let start_yaw = viewport.fly.yaw;
        let start_pitch = viewport.fly.pitch;

        let mut input = viewport_input(UiPoint::new(400.0, 300.0));
        input.pointer_delta = UiPoint::new(100.0, 20.0);
        // The first look frame is skipped to absorb pointer jumps.
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.yaw - start_yaw).abs() < 1.0e-6);

        viewport.handle_input(&mut world, &input);
        let sensitivity = viewport.controls.look_sensitivity;
        assert!((viewport.fly.yaw - (start_yaw - 100.0 * sensitivity)).abs() < 1.0e-4);
        assert!((viewport.fly.pitch - (start_pitch + 20.0 * sensitivity)).abs() < 1.0e-4);

        // Pitch stays clamped.
        input.pointer_delta = UiPoint::new(0.0, 100_000.0);
        viewport.handle_input(&mut world, &input);
        assert!(viewport.fly.pitch <= viewport.controls.pitch_limit + 1.0e-4);
    }

    #[test]
    fn unlocking_the_cursor_stops_free_flight_mouse_look() {
        let mut world = viewport_world();
        world.insert_resource(CursorGrabState(false));
        let mut viewport = fly_viewport(&mut world);
        assert!(world.get_resource::<CursorGrabState>().unwrap().0);

        let mut input = viewport_input(UiPoint::new(400.0, 300.0));
        input.pointer_delta = UiPoint::new(100.0, 0.0);
        viewport.handle_input(&mut world, &input);
        viewport.handle_input(&mut world, &input);
        let yaw_before_unlock = viewport.fly.yaw;
        assert!((yaw_before_unlock - 0.0).abs() > 1.0e-3);

        world.get_resource_mut::<CursorGrabState>().unwrap().0 = false;
        input.pointer_delta = UiPoint::new(100.0, 0.0);
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.yaw - yaw_before_unlock).abs() < 1.0e-6);
    }

    #[test]
    fn text_input_blocks_free_flight_movement() {
        let mut world = viewport_world();
        world.insert_resource(UiInputCapture {
            text: true,
            ..Default::default()
        });
        let mut viewport = fly_viewport(&mut world);
        let start = viewport.fly.position;

        let mut input = viewport_input(UiPoint::new(400.0, 300.0));
        input.keys_down = vec![UiKey::Character('w'), UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        assert!((viewport.fly.position - start).magnitude() < 1.0e-6);
    }

    #[test]
    fn framing_in_free_flight_looks_at_the_target_and_orbits_it() {
        let mut world = viewport_world();
        let mut viewport = fly_viewport(&mut world);
        viewport.fly.position = Point3::new(0.0, 2.0, 10.0);
        let target = Point3::new(0.0, 1.0, 0.0);

        viewport.frame_at(target, 1.0);
        assert!((viewport.fly.position - target).magnitude() - 3.0 < 1.0e-4);
        let expected = (target - viewport.fly.position).normalize();
        assert!((viewport.fly.direction() - expected).magnitude() < 1.0e-4);

        // The orbit pivot is the framed object, and switching modes keeps the
        // camera where it is.
        let framed = viewport.fly.position;
        viewport.set_camera_mode(&mut world, ViewportCameraMode::Orbit);
        assert!((viewport.orbit.target - target).magnitude() < 1.0e-4);
        assert!((viewport.pose().0 - framed).magnitude() < 1.0e-4);
    }

    #[test]
    fn wheel_scales_the_free_flight_speed() {
        let mut world = viewport_world();
        let mut viewport = fly_viewport(&mut world);
        let start = viewport.controls.move_speed;

        let mut input = viewport_input(UiPoint::new(400.0, 300.0));
        input.wheel = UiPoint::new(0.0, 40.0);
        viewport.handle_input(&mut world, &input);
        assert!(viewport.controls.move_speed < start);

        input.wheel = UiPoint::new(0.0, -40.0);
        viewport.handle_input(&mut world, &input);
        assert!((viewport.controls.move_speed - start).abs() < 1.0e-4);
    }

    fn test_scene(id: &str) -> SceneBuilder {
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "m",
            ignit_procgeo::scene::SceneMaterial::Color {
                albedo: [0.5, 0.5, 0.5, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: Some(id.to_string()),
            label: None,
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".to_string(),
            transform: TransformDef::default(),
        });
        scene.lights.push(ignit_procgeo::scene::SceneLight {
            id: Some("light".to_string()),
            ..Default::default()
        });
        scene
    }

    #[test]
    fn sync_reuses_unchanged_models_lights_and_camera() {
        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let scene = test_scene("a");
        viewport.sync(&mut world, &scene, 1);
        let models = world
            .get_component_store::<ModelDescriptor>()
            .unwrap()
            .dense
            .clone();
        let lights = world
            .get_component_store::<LightDescriptor>()
            .unwrap()
            .dense
            .clone();
        let camera = world.get_resource::<ActiveCamera>().unwrap().0;

        viewport.sync(&mut world, &scene, 2);
        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .dense,
            models.as_slice()
        );
        assert_eq!(
            world
                .get_component_store::<LightDescriptor>()
                .unwrap()
                .dense,
            lights.as_slice()
        );
        assert_eq!(world.get_resource::<ActiveCamera>().unwrap().0, camera);

        let mut extended = scene.clone();
        extended.add_entity(EntityDescriptor {
            physics: None,
            id: Some("b".to_string()),
            label: None,
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".to_string(),
            transform: TransformDef::default(),
        });
        viewport.sync(&mut world, &extended, 3);
        let next_models = world
            .get_component_store::<ModelDescriptor>()
            .unwrap()
            .dense
            .clone();
        assert_eq!(next_models.len(), models.len() + 1);
        for entity in &models {
            assert!(next_models.contains(entity));
        }
        assert_eq!(
            world
                .get_component_store::<LightDescriptor>()
                .unwrap()
                .dense,
            lights.as_slice()
        );
    }

    #[test]
    fn sync_adopts_existing_scene_entities_instead_of_cloning_them() {
        let mut world = World::new();
        let scene = test_scene("a");
        let built = scene.build();
        let (mesh, material, transform) = built.into_iter().next().expect("built entity");
        let existing = world.spawn_entity();
        world
            .attach_component(
                &existing,
                ModelDescriptor {
                    label: "a".into(),
                    mesh: std::sync::Arc::new(mesh),
                    materials: vec![material],
                },
            )
            .unwrap();
        let mut instances = ModelInstances::new();
        instances.add_instance(transform);
        world.attach_component(&existing, instances).unwrap();
        let mut viewport = SceneViewport::default();

        viewport.sync(&mut world, &scene, 1);
        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .dense
                .len(),
            1,
            "the existing game entity is adopted instead of duplicated"
        );
        assert_eq!(viewport.preview.models[0].entity, existing);
        assert!(!viewport.preview.models[0].owned);

        let mut moved = scene.clone();
        moved.entities[0].transform.position[0] = 5.0;
        viewport.sync(&mut world, &moved, 2);
        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .dense
                .len(),
            1
        );
        let x = world
            .get_component_store::<ModelInstances>()
            .unwrap()
            .get_component(existing.index)
            .and_then(|instances| instances.0.values().next())
            .map(|transform| transform.position.x)
            .expect("instance");
        assert!((x - 5.0).abs() < 1.0e-5);

        viewport.hide_content(&mut world);
        assert!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .get_component(existing.index)
                .is_some(),
            "adopted entities stay in the game world when the editor hides"
        );
    }

    #[test]
    fn moving_an_entity_updates_its_preview_instance() {
        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let scene = test_scene("a");
        viewport.sync(&mut world, &scene, 1);
        let before = world
            .get_component_store::<ModelDescriptor>()
            .unwrap()
            .dense
            .clone();
        let lights = world
            .get_component_store::<LightDescriptor>()
            .unwrap()
            .dense
            .clone();

        let mut moved = scene.clone();
        moved.entities[0].transform.position[0] = 3.0;
        viewport.sync(&mut world, &moved, 2);

        let store = world.get_component_store::<ModelDescriptor>().unwrap();
        let after = store.dense.clone();
        assert_eq!(after.len(), 1);
        assert_eq!(after, before);
        let instances_store = world.get_component_store::<ModelInstances>().unwrap();
        let instances = instances_store.get_component(after[0]).unwrap();
        let x = instances.0.values().next().unwrap().position.x;
        assert!((x - 3.0).abs() < 1.0e-5);
        assert_eq!(
            world
                .get_component_store::<LightDescriptor>()
                .unwrap()
                .dense,
            lights.as_slice()
        );
    }

    #[test]
    fn ray_plane_finds_the_camera_facing_hit() {
        let origin = Point3::new(0.0, 0.0, 5.0);
        let direction = Vector3::new(0.0, 0.0, -1.0);
        let hit = ray_plane(
            origin,
            direction,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .expect("plane hit");
        assert!((hit - Point3::new(0.0, 0.0, 0.0)).magnitude() < 1.0e-5);

        assert!(
            ray_plane(
                origin,
                Vector3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .is_none()
        );
    }

    #[test]
    fn visual_transform_drags_edit_the_document_as_one_undo_step() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(test_scene("a"))),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let drag = SceneDrag {
            id: "a".into(),
            mode: SceneDragMode::Move,
            start_pointer: UiPoint::new(0.0, 0.0),
            plane_normal: Vector3::new(0.0, 0.0, 1.0),
            plane_point: Point3::new(0.0, 0.0, 0.0),
            grab_offset: Vector3::new(0.0, 0.0, 0.0),
            base_rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
            base_scale: Vector3::new(1.0, 1.0, 1.0),
            moved: true,
        };

        assert!(apply_scene_drag_move(
            &mut world,
            &drag,
            Point3::new(3.0, 2.0, 0.0)
        ));
        let rotation = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(0.5));
        assert!(apply_scene_drag_rotation(&mut world, &drag, rotation));
        assert!(apply_scene_drag_scale(
            &mut world,
            &drag,
            Vector3::new(2.0, 2.0, 2.0)
        ));
        commit_scene_drag(&mut world, &drag);

        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<crate::document::SceneEditorDocument>()
            .unwrap();
        let transform = &document.scene().entities[0].transform;
        assert_eq!(transform.position, [3.0, 2.0, 0.0]);
        assert_eq!(transform.scale, [2.0, 2.0, 2.0]);
        assert!((transform.rotation[0] - rotation.s).abs() < 1.0e-5);
        drop(shell);
        let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
        assert!(shell.can_undo());
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Move object"));
        // All three live property families were part of the same pending edit.
        assert!(!shell.can_undo());
    }

    #[test]
    fn imported_model_bounds_respect_placement_transform() {
        let transform = MathTransform::new(
            Vector3::new(10.0, 2.2, 0.0),
            cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(2.0, 2.0, 2.0),
        );
        let bounds = SceneModelPickBounds(vec![ModelPickBounds {
            id: "helmet".into(),
            parts: vec![ModelPartPickBounds {
                local_min: Vector3::new(-0.5, -0.5, -0.5),
                local_max: Vector3::new(0.5, 0.5, 0.5),
                transforms: vec![transform],
            }],
        }]);
        let origin = Point3::new(10.0, 2.2, 10.0);
        let direction = Vector3::new(0.0, 0.0, -1.0);
        let (along, id) = pick_model_bounds(&bounds, origin, direction).expect("model hit");
        assert_eq!(id, "helmet");
        assert!((along - 9.0).abs() < 1.0e-4, "got {along}");

        assert!(pick_model_bounds(&bounds, origin, Vector3::new(1.0, 0.0, 0.0),).is_none());
    }

    #[test]
    fn torus_picking_is_not_occluded_by_the_floor() {
        let torus = shape_extents(&SceneShape::Torus {
            major_radius: 0.6,
            minor_radius: 0.2,
            major_segments: 20,
            minor_segments: 10,
        });
        let floor = shape_extents(&SceneShape::Plane {
            size: [12.0, 12.0],
            subdivisions: 2,
        });
        let origin = Vector3::new(0.0, 3.0, 0.0);
        let down = Vector3::new(0.0, -1.0, 0.0);
        let torus_hit = ray_aabb(origin, down, -torus, torus).unwrap();
        let floor_hit = ray_aabb(origin, down, -floor, floor).unwrap();
        assert!(torus_hit < floor_hit);
    }
}
