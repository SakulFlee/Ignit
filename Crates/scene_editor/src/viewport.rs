//! Reusable 3D scene viewport: preview spawning, orbit controls, and picking.
//!
//! The standalone scene editor and the unified editor application share this
//! type. It owns the preview entities for the active scene document and keeps
//! an editor camera independent from the scene's own authoring camera.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cgmath::{
    InnerSpace, Matrix4, Point3, Quaternion, Rad, Rotation3, SquareMatrix, Vector3, Vector4,
};
use ignit_audio::{
    Attenuation, AudioBusId, AudioClipHandle, AudioSource as AudioSourceComponent, AudioZone,
    AudioZoneAcoustics, AudioZoneShape, AudioZoneTrigger, AudioZoneTriggerMode, HrtfQuality,
    HrtfSettings, PlaybackSettings,
};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, AnimationClips, AnimationPlayer, CameraDescriptor, CameraDirty, CameraStore,
    CursorGrabState, DeltaTime, EditorCamera, EngineEvent, EngineEvents, GlobalTransform,
    LightDescriptor, LightDirty, LocalTransform, ModelDescriptor, ModelDirty, ModelInstances,
    Position, Rotation, SkeletonComponent, SkinComponent,
};
use ignit_editor::EditorShell;
use ignit_importer_gltf::{GltfImport, GltfImportTask, GltfImporter};
use ignit_light::LightType;
use ignit_material_shader::MaterialShaderDescriptor;
use ignit_math::Transform as MathTransform;
use ignit_model::ModelDescriptor as ImportedModel;
use ignit_procgeo::scene::{
    SceneAudioAcoustics, SceneAudioAttenuation, SceneAudioBus, SceneAudioHrtfQuality,
    SceneAudioSource, SceneAudioTriggerMode, SceneAudioZone, SceneAudioZoneShape, SceneBuilder,
    SceneShape, TransformDef,
};
use ignit_ui::{
    FLOATING_VIEWPORT_BODY, UiDimension, UiDockState, UiEdges, UiHandle, UiId, UiInputCapture,
    UiInputState, UiKey, UiLayout, UiModifiers, UiPoint, UiRect, UiStyle, UiViewportRect,
};

use crate::document::SceneEditorDocument;
use crate::gizmo::{MAX_SELECTION_OUTLINE_SEGMENTS, SceneGizmoLines, SceneSelectionOutline};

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

/// Active transform tool for direct viewport manipulation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SceneTransformTool {
    /// Translate the selected node.
    #[default]
    Move,
    /// Rotate the selected node.
    Rotate,
    /// Scale the selected node.
    Scale,
}

impl SceneTransformTool {
    /// Human-readable tool name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Rotate => "Rotate",
            Self::Scale => "Scale",
        }
    }
}

/// Axis orientation used by the transform gizmo and constrained transforms.
///
/// The orientation affects both the drawn gizmo handles and the world-space
/// directions used for dragging, modal axis locks, and typed transforms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransformOrientation {
    /// Align axes with the world X/Y/Z directions.
    #[default]
    World,
    /// Align axes with the selected model or entity's local rotation.
    Local,
    /// Align axes with the viewport camera: screen right, screen up, and the
    /// direction toward the viewer.
    View,
}

impl TransformOrientation {
    /// Human-readable orientation name.
    pub fn label(self) -> &'static str {
        match self {
            Self::World => "World",
            Self::Local => "Local",
            Self::View => "View",
        }
    }

    /// Orientation option labels in selector order.
    pub const OPTIONS: [&'static str; 3] = ["World", "Local", "View"];

    /// Converts a selector index to an orientation, clamping out-of-range
    /// values to [`Self::World`].
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Local,
            2 => Self::View,
            _ => Self::World,
        }
    }

    /// Selector index for this orientation.
    pub fn index(self) -> usize {
        match self {
            Self::World => 0,
            Self::Local => 1,
            Self::View => 2,
        }
    }
}

/// Visual state of the transform shortcut HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudTone {
    /// The shortcut text is present but not yet a valid command.
    Incomplete,
    /// The shortcut is valid and awaiting confirmation or drag movement.
    Active,
    /// The transform was committed.
    Committed,
    /// The transform was cancelled.
    Cancelled,
}

#[derive(Clone, Debug)]
struct TransformHud {
    text: String,
    tone: HudTone,
    until: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragConstraint {
    Free,
    Axis(u8),
    Plane(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneDragMode {
    Move,
    Rotate,
    Scale,
}

fn axis_vector(index: u8) -> Vector3<f32> {
    match index {
        0 => Vector3::unit_x(),
        1 => Vector3::unit_y(),
        _ => Vector3::unit_z(),
    }
}

/// World-space basis for `orientation`.
///
/// `local_rotation` is the selected object's rotation and `camera_rotation`
/// is the viewport camera rotation (`+X` forward, `+Y` up, `+Z` right). The
/// returned basis is right-handed for every orientation.
fn orientation_axes(
    orientation: TransformOrientation,
    local_rotation: Quaternion<f32>,
    camera_rotation: Quaternion<f32>,
) -> [Vector3<f32>; 3] {
    let normalize = |axis: Vector3<f32>| {
        let magnitude2 = axis.magnitude2();
        if magnitude2 > 1.0e-8 {
            axis / magnitude2.sqrt()
        } else {
            Vector3::unit_x()
        }
    };
    match orientation {
        TransformOrientation::World => [axis_vector(0), axis_vector(1), axis_vector(2)],
        TransformOrientation::Local => [
            normalize(local_rotation * Vector3::unit_x()),
            normalize(local_rotation * Vector3::unit_y()),
            normalize(local_rotation * Vector3::unit_z()),
        ],
        TransformOrientation::View => [
            normalize(camera_rotation * Vector3::unit_z()),
            normalize(camera_rotation * Vector3::unit_y()),
            normalize(-(camera_rotation * Vector3::unit_x())),
        ],
    }
}

fn scaled_components(base: Vector3<f32>, multiplier: [f32; 3]) -> Vector3<f32> {
    let scale = [
        base.x * multiplier[0],
        base.y * multiplier[1],
        base.z * multiplier[2],
    ];
    Vector3::new(
        scale[0].abs().max(0.01).copysign(base.x),
        scale[1].abs().max(0.01).copysign(base.y),
        scale[2].abs().max(0.01).copysign(base.z),
    )
}

/// Local scale multipliers approximating a world-space scale along `axis`.
///
/// Scene transforms store local scale only, so the world axis is projected
/// onto the object's local basis and the off-diagonal shear is dropped.
fn scale_along_world_axis(
    base: Vector3<f32>,
    rotation: Quaternion<f32>,
    axis: Vector3<f32>,
    factor: f32,
) -> Vector3<f32> {
    let local = rotation.conjugate() * axis;
    scaled_components(
        base,
        [
            1.0 + (factor - 1.0) * local.x * local.x,
            1.0 + (factor - 1.0) * local.y * local.y,
            1.0 + (factor - 1.0) * local.z * local.z,
        ],
    )
}

/// Local scale multipliers approximating a world-space scale in the plane
/// perpendicular to `normal`.
fn scale_in_world_plane(
    base: Vector3<f32>,
    rotation: Quaternion<f32>,
    normal: Vector3<f32>,
    factor: f32,
) -> Vector3<f32> {
    let local = rotation.conjugate() * normal;
    scaled_components(
        base,
        [
            1.0 + (factor - 1.0) * (1.0 - local.x * local.x),
            1.0 + (factor - 1.0) * (1.0 - local.y * local.y),
            1.0 + (factor - 1.0) * (1.0 - local.z * local.z),
        ],
    )
}

#[derive(Clone, Debug)]
struct SceneDrag {
    id: String,
    mode: SceneDragMode,
    constraint: DragConstraint,
    modal: bool,
    numeric: String,
    start_pointer: UiPoint,
    screen_origin: Option<UiPoint>,
    camera_right: Vector3<f32>,
    camera_up: Vector3<f32>,
    camera_forward: Vector3<f32>,
    /// World-space basis for the active orientation at drag start.
    axes: [Vector3<f32>; 3],
    world_per_pixel: f32,
    reference_position: Point3<f32>,
    plane_anchor: Point3<f32>,
    plane_start_hit: Point3<f32>,
    base_position: Point3<f32>,
    base_rotation: Quaternion<f32>,
    base_scale: Vector3<f32>,
    /// Base transforms of every compatible selected entity/model.
    targets: Vec<DragTarget>,
    moved: bool,
}

#[derive(Clone, Debug)]
struct DragTarget {
    id: String,
    position: Vector3<f32>,
    rotation: Quaternion<f32>,
    scale: Vector3<f32>,
}

#[derive(Clone, Debug)]
struct PreviewModel {
    id: Option<String>,
    descriptor: ignit_procgeo::scene::EntityDescriptor,
    world_transform: TransformDef,
    material: Option<ignit_procgeo::scene::SceneMaterial>,
    entity: Entity,
    instance: ulid::Ulid,
    /// True when the viewport spawned the entity itself, false when it adopted
    /// an existing scene entity from the host world.
    owned: bool,
}

#[derive(Clone, Debug)]
struct PreviewAssetPart {
    entity: Entity,
    owned: bool,
    local_transforms: Vec<MathTransform>,
    /// Stable instance IDs for preview-owned entities.
    instance_ids: Vec<ulid::Ulid>,
    /// Existing game instances adopted for this placement, keyed by ULID with
    /// the template-local transform that maps to each instance.
    adopted: Vec<(ulid::Ulid, MathTransform)>,
    /// Original host materials for an adopted entity so preview material
    /// overrides can be reverted when the editor hides or changes selection.
    original_materials: Option<Vec<Arc<MaterialShaderDescriptor>>>,
    local_min: Vector3<f32>,
    local_max: Vector3<f32>,
}

#[derive(Clone, Debug)]
struct ImportedAssetTemplates {
    models: Vec<ImportedModel>,
    animations: Vec<Arc<ignit_animation::AnimationClip>>,
}

#[derive(Clone, Debug)]
struct PreviewAssetModel {
    id: Option<String>,
    path: String,
    transform: TransformDef,
    material_overrides: Vec<ignit_procgeo::scene::SceneModelMaterialOverride>,
    parts: Vec<PreviewAssetPart>,
}

#[derive(Clone, Debug)]
struct ModelPartPickBounds {
    mesh: Arc<ignit_mesh::MeshDescriptor>,
    local_min: Vector3<f32>,
    local_max: Vector3<f32>,
    transforms: Vec<MathTransform>,
}

#[derive(Clone, Debug)]
struct ModelPickBounds {
    id: String,
    entity: Option<Entity>,
    parts: Vec<ModelPartPickBounds>,
}

fn resolved_part_transforms(
    world: Option<&World>,
    model: &ModelPickBounds,
    part: &ModelPartPickBounds,
) -> Vec<MathTransform> {
    if let Some(world) = world
        && let Some(entity) = model.entity
        && let Some(global) = world
            .get_component_store::<GlobalTransform>()
            .and_then(|store| store.get_component(entity.index).copied())
    {
        return vec![MathTransform::from_matrix(global.matrix())];
    }
    part.transforms.clone()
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
    audio_sources: Vec<(SceneAudioSource, Entity)>,
    audio_zones: Vec<(SceneAudioZone, Entity)>,
    camera: Option<Entity>,
}

/// Live 3D viewport state for the scene editor.
#[derive(Clone, Debug)]
pub struct SceneViewport {
    preview: PreviewEntities,
    imported_models: HashMap<String, Arc<ImportedAssetTemplates>>,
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
    primary_orbit_drag: Option<UiPoint>,
    pan_drag: Option<UiPoint>,
    middle_pan_drag: Option<UiPoint>,
    scene_drag: Option<SceneDrag>,
    /// Currently selected direct transform tool.
    pub tool: SceneTransformTool,
    /// Axis orientation used by the transform gizmo and constrained edits.
    pub orientation: TransformOrientation,
    /// Optional document node ID to isolate in the viewport.
    isolate: Option<String>,
    /// Gizmo handle currently hovered by the pointer.
    hover_constraint: Option<(SceneTransformTool, DragConstraint)>,
    /// Shortcut/transform HUD state.
    hud: Option<TransformHud>,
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
            primary_orbit_drag: None,
            pan_drag: None,
            middle_pan_drag: None,
            scene_drag: None,
            tool: SceneTransformTool::default(),
            orientation: TransformOrientation::default(),
            isolate: None,
            hover_constraint: None,
            hud: None,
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

    /// Whether a direct viewport transform drag or modal G/R/S operation owns
    /// pointer and keyboard input.
    pub fn is_transforming(&self) -> bool {
        self.scene_drag.is_some()
    }

    /// Returns the active transform shortcut HUD text and tone.
    pub fn hud(&self) -> Option<(&str, HudTone)> {
        let hud = self.hud.as_ref()?;
        if hud.until.is_some_and(|until| Instant::now() >= until) {
            return None;
        }
        Some((&hud.text, hud.tone))
    }

    /// World-space placement target for newly imported models.
    ///
    /// In orbit mode this is the orbit pivot; in free-flight it is the point a
    /// short distance ahead of the camera.
    pub fn placement_target(&self) -> Point3<f32> {
        if self.is_flying() {
            self.fly.position + self.fly.direction() * 5.0
        } else {
            self.orbit.target
        }
    }

    /// World-space placement target for a model dropped at `pointer`.
    ///
    /// Intersects the viewport ray with the `Y = 0` ground plane so dropped
    /// assets land under the cursor; falls back to [`Self::placement_target`]
    /// when there is no active camera or the ray misses the ground in front of
    /// the viewer.
    pub fn placement_target_at(
        &self,
        world: &World,
        viewport: &UiRect,
        pointer: UiPoint,
    ) -> Point3<f32> {
        if let Some((origin, direction)) = viewport_ray(world, viewport, pointer)
            && let Some(hit) = ray_plane(
                origin,
                direction,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::unit_y(),
            )
        {
            let offset = hit - origin;
            if offset.dot(direction) > 0.0 && offset.magnitude() < 500.0 {
                return hit;
            }
        }
        self.placement_target()
    }

    fn set_hud(&mut self, text: impl Into<String>, tone: HudTone, linger: Option<Duration>) {
        self.hud = Some(TransformHud {
            text: text.into(),
            tone,
            until: linger.map(|duration| Instant::now() + duration),
        });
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
        self.primary_orbit_drag = None;
        self.pan_drag = None;
        self.middle_pan_drag = None;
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

    /// The node ID currently isolated in the viewport, if any.
    pub fn isolated(&self) -> Option<&str> {
        self.isolate.as_deref()
    }

    /// Isolates one document node by ID, or clears isolation with `None`.
    ///
    /// Isolation only affects preview spawning; the next sync hides other
    /// scene geometry so the selected object can be inspected unobstructed.
    pub fn set_isolated(&mut self, id: Option<String>) {
        if self.isolate == id {
            return;
        }
        self.isolate = id;
        self.revision = u64::MAX;
    }

    /// Toggles isolation for the active document selection.
    ///
    /// Returns the newly isolated node ID, or `None` when isolation was
    /// cleared or there was no selection.
    pub fn toggle_isolated_selection(&mut self, world: &World) -> Option<String> {
        let selected = world
            .get_resource::<EditorShell>()
            .and_then(|shell| shell.selection().primary().map(str::to_string));
        let next = match (selected, self.isolate.clone()) {
            (None, _) => None,
            (Some(id), Some(current)) if id == current => None,
            (Some(id), _) => Some(id),
        };
        self.set_isolated(next.clone());
        next
    }

    /// Marks the preview stale so the next [`sync`](Self::sync) respawns it.
    pub fn invalidate(&mut self) {
        self.revision = u64::MAX;
    }

    /// Revision of the document currently shown in the viewport.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the preview entity representing a procedural scene entity ID.
    ///
    /// Imported models and lights expose their entities through their own
    /// preview data; this returns only procedural entities spawned from
    /// [`SceneBuilder::entities`](ignit_procgeo::scene::SceneBuilder::entities).
    pub fn preview_model_entity(&self, object_id: &str) -> Option<Entity> {
        self.preview
            .models
            .iter()
            .find(|model| model.id.as_deref() == Some(object_id))
            .map(|model| model.entity)
    }

    /// Moves a procedural preview model to a new world and local transform.
    ///
    /// Used by the editor's isolated physics preview to render simulated
    /// poses without mutating the authored scene document. Returns whether a
    /// preview model with `object_id` exists. Authoring transforms are restored
    /// by invalidating the viewport and syncing the document again.
    pub fn set_preview_model_transform(
        &mut self,
        world: &mut World,
        object_id: &str,
        world_transform: TransformDef,
        local_transform: TransformDef,
    ) -> bool {
        let Some(model) = self
            .preview
            .models
            .iter_mut()
            .find(|model| model.id.as_deref() == Some(object_id))
        else {
            return false;
        };
        update_preview_instance(
            world,
            model.entity,
            model.instance,
            MathTransform::from(world_transform.clone()),
            MathTransform::from(local_transform.clone()),
        );
        model.world_transform = world_transform;
        model.descriptor.transform = local_transform;
        true
    }

    /// Short names of every ECS component attached to the preview entity or
    /// entities representing `object_id` in the scene document.
    ///
    /// Procedural entities map to one preview entity, imported models aggregate
    /// the components of all mesh parts (including skins and animation
    /// components), and lights map to their preview light entity. Objects with
    /// no realized preview entity, such as the authoring camera or environment,
    /// return an empty list. Results are sorted and deduplicated so outliner
    /// expansion is stable across frames.
    pub fn object_component_names(&self, world: &World, object_id: &str) -> Vec<String> {
        let mut entities = Vec::new();
        if let Some(model) = self
            .preview
            .models
            .iter()
            .find(|model| model.id.as_deref() == Some(object_id))
        {
            entities.push(model.entity);
        }
        for model in self
            .preview
            .asset_models
            .iter()
            .filter(|model| model.id.as_deref() == Some(object_id))
        {
            entities.extend(model.parts.iter().map(|part| part.entity));
        }
        for (light, entity) in &self.preview.lights {
            if light.id.as_deref() == Some(object_id) {
                entities.push(*entity);
            }
        }
        for (source, entity) in &self.preview.audio_sources {
            if source.id.as_deref() == Some(object_id) {
                entities.push(*entity);
            }
        }
        for (zone, entity) in &self.preview.audio_zones {
            if zone.id.as_deref() == Some(object_id) {
                entities.push(*entity);
            }
        }

        let mut names = Vec::new();
        for entity in entities {
            for (_, name) in world.entity_components(&entity) {
                let short = name.rsplit("::").next().unwrap_or(name);
                if !names.iter().any(|existing| existing == short) {
                    names.push(short.to_string());
                }
            }
        }
        names.sort_unstable();
        names
    }

    /// Rebuilds preview entities when the document revision changed.
    pub fn sync(&mut self, world: &mut World, scene: &SceneBuilder, revision: u64) {
        if revision == self.revision {
            return;
        }
        // Keep the editor camera alive across edits: recreating it on every
        // undo or duplicate disturbs camera realization and lighting.
        self.revision = revision;

        let mut previous = std::mem::take(&mut self.preview.models);
        let mut claimed: HashSet<Entity> = previous.iter().map(|model| model.entity).collect();
        claimed.extend(
            self.preview
                .asset_models
                .iter()
                .flat_map(|model| model.parts.iter().map(|part| part.entity)),
        );
        let mut next = Vec::with_capacity(scene.entities.len());
        for entity in &scene.entities {
            if let Some(isolate) = self.isolate.as_deref()
                && entity.id.as_deref() != Some(isolate)
            {
                continue;
            }
            let world_transform =
                scene.compose_parent_world(entity.id.as_deref(), &entity.transform);
            let transform = MathTransform::from(world_transform.clone());
            let local_transform = MathTransform::from(entity.transform.clone());
            let material_spec = scene.materials.get(&entity.material).cloned();
            if let Some(index) = previous.iter().position(|model| {
                model.id == entity.id
                    && model.descriptor.shape == entity.shape
                    && model.descriptor.material == entity.material
                    && model.material == material_spec
                    && model.descriptor.material_override == entity.material_override
            }) {
                // Transform-only edits keep the existing realization and just
                // move its stable instance. Avoid generating every mesh and
                // material in the scene on each drag frame.
                let mut model = previous.remove(index);
                update_preview_instance(
                    world,
                    model.entity,
                    model.instance,
                    transform,
                    local_transform,
                );
                model.descriptor = entity.clone();
                model.world_transform = world_transform;
                next.push(model);
                continue;
            }
            if let Some(index) = previous.iter().position(|model| model.id == entity.id) {
                // Shape or material edits update the same realized entity in
                // place. Spawning a replacement here leaves adopted host
                // entities behind and makes one object look like two.
                let old = previous.remove(index);
                let mesh = std::sync::Arc::new(entity.shape.generate());
                let material = scene.entity_material_shader(entity);
                let label = entity
                    .label
                    .clone()
                    .or_else(|| entity.id.clone())
                    .unwrap_or_else(|| "scene entity".to_string());
                let _ = world.attach_component(
                    &old.entity,
                    ModelDescriptor {
                        label,
                        mesh,
                        materials: vec![material],
                    },
                );
                let _ = world.attach_component(&old.entity, ModelDirty(true));
                update_preview_instance(
                    world,
                    old.entity,
                    old.instance,
                    transform,
                    local_transform,
                );
                next.push(PreviewModel {
                    id: entity.id.clone(),
                    descriptor: entity.clone(),
                    world_transform: world_transform.clone(),
                    material: material_spec,
                    entity: old.entity,
                    instance: old.instance,
                    owned: old.owned,
                });
                continue;
            }
            let mesh = std::sync::Arc::new(entity.shape.generate());
            let material = scene.entity_material_shader(entity);
            // In an in-game editor overlay, the host game usually already
            // spawned the same scene. Adopt that entity instead of spawning a
            // duplicate preview, so moves and edits stay visible in-game.
            let adopted = find_existing_model(world, &mesh, &material, &transform, &claimed);
            if let Some((world_entity, instance)) = adopted {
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
                // An adopted host entity may already be realized. Mark it dirty
                // so material/shape edits re-realize without needing a move.
                let _ = world.attach_component(&world_entity, ModelDirty(true));
                update_preview_instance(world, world_entity, instance, transform, local_transform);
                next.push(PreviewModel {
                    id: entity.id.clone(),
                    descriptor: entity.clone(),
                    world_transform: world_transform.clone(),
                    material: material_spec,
                    entity: world_entity,
                    instance,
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
            let mut instances = ModelInstances::new();
            let instance = instances.add_instance(transform);
            let _ = world.attach_component(&world_entity, instances);
            let _ = world.attach_component(&world_entity, ModelDirty(true));
            next.push(PreviewModel {
                id: entity.id.clone(),
                descriptor: entity.clone(),
                world_transform,
                material: material_spec,
                entity: world_entity,
                instance,
                owned: true,
            });
        }
        for model in previous {
            if model.owned {
                world.despawn_entity(&model.entity);
            }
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

        self.sync_audio_sources(world, scene);
        self.sync_audio_zones(world, scene);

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
            if let Some(isolate) = self.isolate.as_deref()
                && id.as_deref() != Some(isolate)
            {
                continue;
            }
            let placement_def = scene.model_world_transform(model);
            let placement = MathTransform::from(placement_def.clone());
            if let Some(position) = previous.iter().position(|entry| {
                entry.id == id
                    && entry.path == model.path
                    && entry.material_overrides == model.material_overrides
            }) {
                let mut entry = previous.remove(position);
                for part in &entry.parts {
                    apply_asset_transform(world, part, &placement);
                }
                entry.transform = placement_def;
                next.push(entry);
                continue;
            }
            if let Some(position) = previous.iter().position(|entry| entry.id == id) {
                for part in previous.remove(position).parts {
                    if part.owned {
                        world.despawn_entity(&part.entity);
                    } else {
                        restore_adopted_materials(world, &part);
                    }
                }
            }
            let asset = if let Some(asset) = self.imported_models.get(&model.path) {
                Arc::clone(asset)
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
                let asset = Arc::new(ImportedAssetTemplates {
                    models: result.models,
                    animations: result.animations,
                });
                self.imported_models
                    .insert(model.path.clone(), Arc::clone(&asset));
                asset
            };
            let templates = &asset.models;
            let animations = &asset.animations;
            let mut parts = Vec::with_capacity(templates.len());
            for (part_index, template) in templates.iter().enumerate() {
                let local_transforms = template.transforms.values().copied().collect::<Vec<_>>();
                let (local_min, local_max) = mesh_bounds(&template.mesh.vertices).unwrap_or((
                    Vector3::new(-0.05, -0.05, -0.05),
                    Vector3::new(0.05, 0.05, 0.05),
                ));
                let mut materials = template.materials.clone();
                for (slot, material) in materials.iter_mut().enumerate() {
                    if let Some(overridden) = model
                        .material_overrides
                        .iter()
                        .find(|entry| entry.part == part_index as u32 && entry.slot == slot as u32)
                    {
                        *material = Arc::new(ignit_shader_pbr::apply_pbr_material_override(
                            material.as_ref(),
                            &overridden.material,
                        ));
                    }
                }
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
                    let original_materials = world
                        .get_component_store::<ModelDescriptor>()
                        .and_then(|store| {
                            store
                                .get_component(entity.index)
                                .map(|descriptor| descriptor.materials.clone())
                        });
                    let part = PreviewAssetPart {
                        entity,
                        owned: false,
                        local_transforms,
                        instance_ids: Vec::new(),
                        adopted: instances,
                        original_materials,
                        local_min,
                        local_max,
                    };
                    let has_override = model
                        .material_overrides
                        .iter()
                        .any(|entry| entry.part == part_index as u32 && entry.slot == 0);
                    if has_override {
                        apply_adopted_materials(world, &part, &materials);
                    }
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
                        materials,
                    },
                );
                if let Some(skin) = &template.skin {
                    let _ = world.attach_component(&entity, SkinComponent(skin.clone()));
                }
                if let Some(skeleton_descriptor) = &template.skeleton {
                    let skeleton = ignit_animation::Skeleton::from_descriptor(skeleton_descriptor);
                    let _ = world.attach_component(&entity, SkeletonComponent(skeleton));
                    if !animations.is_empty() {
                        let _ = world.attach_component(&entity, AnimationClips(animations.clone()));
                        if let Some(first) = animations.first() {
                            let _ = world
                                .attach_component(&entity, AnimationPlayer::new(first.clone()));
                        }
                    }
                }
                let part = PreviewAssetPart {
                    entity,
                    owned: true,
                    instance_ids: local_transforms
                        .iter()
                        .map(|_| ulid::Ulid::generate())
                        .collect(),
                    local_transforms,
                    adopted: Vec::new(),
                    original_materials: None,
                    local_min,
                    local_max,
                };
                apply_asset_transform(world, &part, &placement);
                parts.push(part);
            }
            next.push(PreviewAssetModel {
                id,
                path: model.path.clone(),
                transform: placement_def,
                material_overrides: model.material_overrides.clone(),
                parts,
            });
        }
        for leftover in previous {
            for part in leftover.parts {
                if part.owned {
                    world.despawn_entity(&part.entity);
                } else {
                    restore_adopted_materials(world, &part);
                }
            }
        }
        self.preview.asset_models = next;
        let bounds = self.pick_bounds(world);
        world.insert_resource(bounds);
    }

    fn pick_bounds(&self, world: &World) -> SceneModelPickBounds {
        let mut targets = Vec::new();
        let Some(descriptors) = world.get_component_store::<ModelDescriptor>() else {
            return SceneModelPickBounds::default();
        };
        for model in &self.preview.models {
            let Some(id) = model.id.clone() else {
                continue;
            };
            let Some(descriptor) = descriptors.get_component(model.entity.index) else {
                continue;
            };
            let Some((min, max)) = mesh_bounds(&descriptor.mesh.vertices) else {
                continue;
            };
            targets.push(ModelPickBounds {
                id,
                entity: Some(model.entity),
                parts: vec![ModelPartPickBounds {
                    mesh: Arc::clone(&descriptor.mesh),
                    local_min: min,
                    local_max: max,
                    transforms: vec![MathTransform::from(model.world_transform.clone())],
                }],
            });
        }
        for entry in &self.preview.asset_models {
            let Some(id) = entry.id.clone() else {
                continue;
            };
            let placement = MathTransform::from(entry.transform.clone());
            let parts = entry
                .parts
                .iter()
                .filter_map(|part| {
                    let descriptor = descriptors.get_component(part.entity.index)?;
                    Some(ModelPartPickBounds {
                        mesh: Arc::clone(&descriptor.mesh),
                        local_min: part.local_min,
                        local_max: part.local_max,
                        transforms: part
                            .local_transforms
                            .iter()
                            .map(|local| {
                                MathTransform::from_matrix(
                                    placement.to_matrix() * local.to_matrix(),
                                )
                            })
                            .collect(),
                    })
                })
                .collect::<Vec<_>>();
            if !parts.is_empty() {
                targets.push(ModelPickBounds {
                    id,
                    entity: None,
                    parts,
                });
            }
        }
        SceneModelPickBounds(targets)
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

    fn orbit_by_drag(&mut self, last: UiPoint, current: UiPoint) {
        let dx = current.x - last.x;
        let dy = current.y - last.y;
        self.orbit.yaw = (self.orbit.yaw - dx * 0.01) % std::f32::consts::TAU;
        self.orbit.pitch = (self.orbit.pitch + dy * 0.01).clamp(-1.4, 1.4);
    }

    /// Removes scene geometry while keeping the editor camera alive.
    ///
    /// Used by hosts that show a non-scene document in the same viewport.
    pub fn hide_content(&mut self, world: &mut World) {
        self.exit_free_flight(world);
        self.despawn_models(world);
        self.despawn_lights(world);
        self.despawn_audio_sources(world);
        self.despawn_audio_zones(world);
        self.hide_transform_gizmo(world);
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
                } else {
                    restore_adopted_materials(world, &part);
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

    fn sync_audio_sources(&mut self, world: &mut World, scene: &SceneBuilder) {
        let sources_match = self.preview.audio_sources.len() == scene.audio_sources.len()
            && self
                .preview
                .audio_sources
                .iter()
                .zip(&scene.audio_sources)
                .all(|((old, _), new)| old == new);
        if sources_match {
            return;
        }
        self.despawn_audio_sources(world);
        for source in &scene.audio_sources {
            let entity = world.spawn_entity();
            let _ = world.attach_component(&entity, audio_source_component(source));
            let _ = world.attach_component(
                &entity,
                Position(Point3::new(
                    source.position[0],
                    source.position[1],
                    source.position[2],
                )),
            );
            self.preview.audio_sources.push((source.clone(), entity));
        }
    }

    fn sync_audio_zones(&mut self, world: &mut World, scene: &SceneBuilder) {
        let zones_match = self.preview.audio_zones.len() == scene.audio_zones.len()
            && self
                .preview
                .audio_zones
                .iter()
                .zip(&scene.audio_zones)
                .all(|((old, _), new)| old == new);
        if zones_match {
            return;
        }
        self.despawn_audio_zones(world);
        for zone in &scene.audio_zones {
            let entity = world.spawn_entity();
            let _ = world.attach_component(&entity, audio_zone_component(zone));
            if let Some(trigger) = &zone.trigger {
                let _ = world.attach_component(&entity, audio_zone_trigger_component(trigger));
            }
            let _ = world.attach_component(
                &entity,
                Position(Point3::new(
                    zone.position[0],
                    zone.position[1],
                    zone.position[2],
                )),
            );
            let _ = world.attach_component(
                &entity,
                Rotation(Quaternion::new(
                    zone.rotation[0],
                    zone.rotation[1],
                    zone.rotation[2],
                    zone.rotation[3],
                )),
            );
            self.preview.audio_zones.push((zone.clone(), entity));
        }
    }

    fn despawn_audio_sources(&mut self, world: &mut World) {
        for (_, entity) in self.preview.audio_sources.drain(..) {
            world.despawn_entity(&entity);
        }
    }

    fn despawn_audio_zones(&mut self, world: &mut World) {
        for (_, entity) in self.preview.audio_zones.drain(..) {
            world.despawn_entity(&entity);
        }
    }

    fn tool_mode(tool: SceneTransformTool) -> SceneDragMode {
        match tool {
            SceneTransformTool::Move => SceneDragMode::Move,
            SceneTransformTool::Rotate => SceneDragMode::Rotate,
            SceneTransformTool::Scale => SceneDragMode::Scale,
        }
    }

    fn start_scene_drag(
        &mut self,
        world: &mut World,
        id: &str,
        input: &UiInputState,
        mode: SceneDragMode,
        constraint: DragConstraint,
        modal: bool,
    ) {
        let Some(viewport) = world
            .get_resource::<UiViewportRect>()
            .and_then(|viewport| viewport.rect())
        else {
            return;
        };
        let Some(base) = selected_transform(world, id) else {
            return;
        };
        let targets = selected_drag_targets(world, id, base);
        let (_, rotation) = self.pose();
        let axes = orientation_axes(self.orientation, base.rotation, rotation);
        let camera_right = rotation * Vector3::unit_z();
        let camera_up = rotation * Vector3::unit_y();
        let camera_forward = rotation * Vector3::unit_x();
        let base_position = base.position_point();
        let reference_position = selected_position(world).unwrap_or(base_position);
        let screen_origin = project_world_point(world, &viewport, reference_position);
        let world_per_pixel = screen_plane_delta(
            world,
            &viewport,
            reference_position,
            camera_right,
            camera_up,
            0.0,
            1.0,
        )
        .map(|delta| delta.magnitude())
        .unwrap_or(0.01)
        .max(1.0e-5);
        let plane_start_hit = match constraint {
            DragConstraint::Plane(index) => viewport_ray(world, &viewport, input.pointer)
                .and_then(|(origin, direction)| {
                    ray_plane(origin, direction, reference_position, axes[index as usize])
                })
                .unwrap_or(reference_position),
            _ => reference_position,
        };
        self.scene_drag = Some(SceneDrag {
            id: id.to_string(),
            mode,
            constraint,
            modal,
            numeric: String::new(),
            start_pointer: input.pointer,
            screen_origin,
            camera_right,
            camera_up,
            camera_forward,
            axes,
            world_per_pixel,
            reference_position,
            plane_anchor: reference_position,
            plane_start_hit,
            base_position,
            base_rotation: base.rotation,
            base_scale: base.scale,
            targets,
            moved: false,
        });
        self.press_start = None;
        self.pan_drag = None;
        self.middle_pan_drag = None;
        self.orbit_drag = None;
        self.primary_orbit_drag = None;
        self.hover_constraint = None;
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
        let pointer_moved = dx * dx + dy * dy >= 4.0;
        let numeric = drag.numeric.parse::<f32>().ok();
        if !pointer_moved && numeric.is_none() {
            return false;
        }
        drag.moved = true;
        let mode = drag.mode;
        let constraint = drag.constraint;
        let base_position = drag.base_position;
        let reference_position = drag.reference_position;
        let axes = drag.axes;
        match mode {
            SceneDragMode::Move => {
                let delta = if let Some(value) = numeric {
                    match constraint {
                        DragConstraint::Axis(index) => axes[index as usize] * value,
                        _ => drag.camera_forward * value,
                    }
                } else {
                    let screen_delta = screen_plane_delta(
                        world,
                        viewport,
                        reference_position,
                        drag.camera_right,
                        drag.camera_up,
                        dx,
                        dy,
                    )
                    .unwrap_or_else(|| {
                        drag.camera_right * dx * drag.world_per_pixel
                            - drag.camera_up * dy * drag.world_per_pixel
                    });
                    match constraint {
                        DragConstraint::Free => screen_delta,
                        DragConstraint::Axis(index) => {
                            let axis = axes[index as usize];
                            let screen_axis =
                                screen_axis_per_world(world, viewport, reference_position, axis);
                            if let Some((sx, sy)) = screen_axis
                                && sx * sx + sy * sy >= 9.0
                            {
                                axis * ((dx * sx + dy * sy) / (sx * sx + sy * sy))
                            } else {
                                // Axis is pointing nearly straight at the camera.
                                // Use vertical pointer motion as the depth control
                                // instead of falling into a degenerate plane hit.
                                let sign = if axis.dot(drag.camera_forward) >= 0.0 {
                                    1.0
                                } else {
                                    -1.0
                                };
                                axis * (-dy * drag.world_per_pixel * 2.0 * sign)
                            }
                        }
                        DragConstraint::Plane(index) => {
                            let normal = axes[index as usize];
                            viewport_ray(world, viewport, input.pointer)
                                .and_then(|(origin, direction)| {
                                    ray_plane(origin, direction, drag.plane_anchor, normal)
                                })
                                .map(|hit| hit - drag.plane_start_hit)
                                .unwrap_or_else(|| screen_delta - normal * normal.dot(screen_delta))
                        }
                    }
                };
                let position = base_position + delta;
                apply_scene_drag_move(world, drag, position)
            }
            SceneDragMode::Rotate => {
                let axis = match constraint {
                    DragConstraint::Axis(index) => axes[index as usize],
                    _ => drag.camera_forward,
                };
                let angle = if let Some(value) = numeric {
                    value.to_radians()
                } else {
                    let origin = drag.screen_origin.unwrap_or(drag.start_pointer);
                    let v0 = Vector3::new(
                        drag.start_pointer.x - origin.x,
                        drag.start_pointer.y - origin.y,
                        0.0,
                    );
                    let v1 =
                        Vector3::new(input.pointer.x - origin.x, input.pointer.y - origin.y, 0.0);
                    let screen_angle = if v0.magnitude2() >= 4.0 && v1.magnitude2() >= 4.0 {
                        (v0.x * v1.y - v0.y * v1.x).atan2(v0.x * v1.x + v0.y * v1.y)
                    } else {
                        dx * 0.01
                    };
                    let sign = if axis.dot(drag.camera_forward) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    };
                    screen_angle * sign
                };
                let delta = Quaternion::from_axis_angle(axis, Rad(angle));
                let rotation = (delta * drag.base_rotation).normalize();
                apply_scene_drag_rotation(world, drag, rotation)
            }
            SceneDragMode::Scale => {
                let factor = if let Some(value) = numeric {
                    value
                } else {
                    match constraint {
                        DragConstraint::Free => (1.0 + (dx - dy) * 0.01).max(0.02),
                        DragConstraint::Axis(index) => {
                            let axis = axes[index as usize];
                            let dir =
                                screen_axis_direction(world, viewport, reference_position, axis);
                            (1.0 + (dx * dir.x + dy * dir.y) * 0.01).max(0.02)
                        }
                        DragConstraint::Plane(index) => {
                            let indices = match index {
                                0 => [1u8, 2],
                                1 => [0u8, 2],
                                _ => [0u8, 1],
                            };
                            let mut total = 0.0;
                            for axis_index in indices {
                                let dir = screen_axis_direction(
                                    world,
                                    viewport,
                                    reference_position,
                                    axes[axis_index as usize],
                                );
                                total += dx * dir.x + dy * dir.y;
                            }
                            (1.0 + total * 0.005).max(0.02)
                        }
                    }
                };
                let factor = factor.clamp(0.02, 100.0);
                apply_scene_drag_scale(world, drag, factor, constraint, axes)
            }
        }
    }

    fn refresh_active_hud(&mut self) {
        let Some(drag) = self.scene_drag.as_ref() else {
            return;
        };
        let text = drag_hud_text(drag);
        if drag.modal {
            let valid_numeric = drag.numeric.is_empty() || drag.numeric.parse::<f32>().is_ok();
            let activated =
                drag.moved || drag.constraint != DragConstraint::Free || !drag.numeric.is_empty();
            let tone = if !valid_numeric || !activated {
                HudTone::Incomplete
            } else {
                HudTone::Active
            };
            self.set_hud(text, tone, None);
        } else if drag.moved {
            self.set_hud(text, HudTone::Active, None);
        }
    }

    fn handle_modal_transform(
        &mut self,
        world: &mut World,
        viewport: &UiRect,
        input: &UiInputState,
    ) -> Option<ViewportPick> {
        let mut confirm = false;
        let mut cancel = false;
        if let Some(drag) = self.scene_drag.as_mut().filter(|drag| drag.modal) {
            let previous_constraint = drag.constraint;
            for key in &input.keys_pressed {
                match key {
                    UiKey::Character('x') | UiKey::Character('X') => {
                        drag.constraint = if input.modifiers.shift {
                            DragConstraint::Plane(0)
                        } else {
                            DragConstraint::Axis(0)
                        };
                    }
                    UiKey::Character('y') | UiKey::Character('Y') => {
                        drag.constraint = if input.modifiers.shift {
                            DragConstraint::Plane(1)
                        } else {
                            DragConstraint::Axis(1)
                        };
                    }
                    UiKey::Character('z') | UiKey::Character('Z') => {
                        drag.constraint = if input.modifiers.shift {
                            DragConstraint::Plane(2)
                        } else {
                            DragConstraint::Axis(2)
                        };
                    }
                    UiKey::Character(character)
                        if character.is_ascii_digit() || *character == '.' || *character == '-' =>
                    {
                        drag.numeric.push(*character);
                    }
                    UiKey::Backspace => {
                        drag.numeric.pop();
                    }
                    UiKey::ArrowLeft | UiKey::ArrowDown => {
                        nudge_modal_numeric(drag, -1.0, input.modifiers.shift);
                    }
                    UiKey::ArrowRight | UiKey::ArrowUp => {
                        nudge_modal_numeric(drag, 1.0, input.modifiers.shift);
                    }
                    UiKey::Enter => confirm = true,
                    UiKey::Escape => cancel = true,
                    _ => {}
                }
            }
            if input.primary_pressed {
                confirm = true;
            }
            if input.secondary_pressed {
                cancel = true;
            }
            if drag.constraint != previous_constraint
                && let DragConstraint::Plane(index) = drag.constraint
            {
                let normal = drag.axes[index as usize];
                drag.plane_start_hit = viewport_ray(world, viewport, drag.start_pointer)
                    .and_then(|(origin, direction)| {
                        ray_plane(origin, direction, drag.plane_anchor, normal)
                    })
                    .unwrap_or(drag.plane_anchor);
            }
        }
        if cancel {
            if let Some(drag) = self.scene_drag.take() {
                let text = format!("{} cancelled", drag_hud_text(&drag));
                self.set_hud(text, HudTone::Cancelled, Some(Duration::from_millis(900)));
                if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                    shell.revert_pending();
                }
                return Some(ViewportPick::Entity(drag.id));
            }
            return None;
        }
        if self.scene_drag.as_ref().is_some_and(|drag| drag.modal) {
            self.update_scene_drag(world, viewport, input);
            self.refresh_active_hud();
        }
        if confirm && let Some(drag) = self.scene_drag.take() {
            let text = drag_hud_text(&drag);
            commit_scene_drag(world, &drag);
            if drag.moved {
                self.set_hud(text, HudTone::Committed, Some(Duration::from_millis(1200)));
            } else {
                self.hud = None;
            }
            return Some(ViewportPick::Entity(drag.id));
        }
        None
    }

    /// Handles zoom, orbit, free-flight, and picking for the viewport.
    ///
    /// In orbit mode a click selects and a left-button drag on empty space
    /// pans; Shift+left-drag or middle-button drag pans regardless of scene
    /// geometry, while Alt+left-drag or right-button drag orbits. Shift-click
    /// adds the picked scene object to the selection, and Ctrl/Cmd-click
    /// toggles it. In free-flight mode WASD moves, Q/E descend and rise, Shift
    /// boosts, and the mouse looks while the viewport owns the pointer. `G`
    /// toggles the modes and `Esc` leaves free-flight.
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
            self.middle_pan_drag = None;
            self.orbit_drag = None;
            self.primary_orbit_drag = None;
            self.scene_drag = None;
            return None;
        };
        let over_window = ignit_ui::window_at(world, input.pointer).is_some();
        let inside = viewport.contains(input.pointer) && !over_window;
        let text_input = world
            .get_resource::<UiInputCapture>()
            .is_some_and(|capture| capture.text);

        // A modal transform owns keyboard/pointer input until confirm/cancel.
        if self.scene_drag.as_ref().is_some_and(|drag| drag.modal) {
            return self.handle_modal_transform(world, &viewport, input);
        }
        let selected_id = selected_node_id(world);
        self.hover_constraint =
            if !text_input && inside && selected_id.is_some() && !self.is_transforming() {
                gizmo_hit(
                    world,
                    &viewport,
                    input.pointer,
                    self.tool,
                    self.orientation,
                    self.pose().1,
                )
                .map(|constraint| (self.tool, constraint))
            } else {
                None
            };
        if !text_input {
            for key in &input.keys_pressed {
                match key {
                    UiKey::Character('1') => self.tool = SceneTransformTool::Move,
                    UiKey::Character('2') => self.tool = SceneTransformTool::Rotate,
                    UiKey::Character('3') => self.tool = SceneTransformTool::Scale,
                    UiKey::Character('v') | UiKey::Character('V') => {
                        self.toggle_camera_mode(world);
                    }
                    _ => {}
                }
            }
            if let Some(id) = selected_id.as_deref() {
                let modal_tool = input.keys_pressed.iter().find_map(|key| match key {
                    UiKey::Character('g') | UiKey::Character('G') => Some(SceneTransformTool::Move),
                    UiKey::Character('r') | UiKey::Character('R') => {
                        Some(SceneTransformTool::Rotate)
                    }
                    UiKey::Character('s') | UiKey::Character('S') => {
                        Some(SceneTransformTool::Scale)
                    }
                    _ => None,
                });
                if let Some(tool) = modal_tool {
                    self.tool = tool;
                    self.start_scene_drag(
                        world,
                        id,
                        input,
                        Self::tool_mode(tool),
                        DragConstraint::Free,
                        true,
                    );
                    self.refresh_active_hud();
                    return None;
                }
            }
        }
        // Edge-detect the camera toggle against the held set so key auto-repeat
        // cannot flip the mode repeatedly while G is held with nothing selected.
        let toggle_held =
            !text_input && selected_id.is_none() && input.key_down(UiKey::Character('g'));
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
                if selection_modifiers(input.modifiers) {
                    self.press_start = Some(input.pointer);
                } else if let Some(id) = selected_node_id(world)
                    && let Some(constraint) = gizmo_hit(
                        world,
                        &viewport,
                        input.pointer,
                        self.tool,
                        self.orientation,
                        self.pose().1,
                    )
                {
                    self.start_scene_drag(
                        world,
                        &id,
                        input,
                        Self::tool_mode(self.tool),
                        constraint,
                        false,
                    );
                } else if let Some(id) = pick_entity(world, &viewport, input.pointer) {
                    select_id(world, &id);
                    self.start_scene_drag(
                        world,
                        &id,
                        input,
                        Self::tool_mode(self.tool),
                        DragConstraint::Free,
                        false,
                    );
                } else {
                    self.press_start = Some(input.pointer);
                }
            }
            if input.primary_down && self.scene_drag.is_some() {
                let _ = self.update_scene_drag(world, &viewport, input);
                self.refresh_active_hud();
            }
            if input.primary_released {
                if self.scene_drag.is_some() {
                    let _ = self.update_scene_drag(world, &viewport, input);
                    if let Some(drag) = self.scene_drag.take() {
                        let text = drag_hud_text(&drag);
                        commit_scene_drag(world, &drag);
                        if drag.moved {
                            self.set_hud(
                                text,
                                HudTone::Committed,
                                Some(Duration::from_millis(600)),
                            );
                        } else if self.hud.as_ref().is_some_and(|hud| hud.until.is_none()) {
                            self.hud = None;
                        }
                        return Some(ViewportPick::Entity(drag.id));
                    }
                }
                let click = self.press_start.take();
                if let Some(point) = click {
                    return Some(select_at(world, &viewport, point, input.modifiers));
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
        if input.middle_pressed && inside {
            self.middle_pan_drag = Some(input.pointer);
        }
        if input.primary_pressed && inside {
            if selection_modifiers(input.modifiers) {
                // Shift/Ctrl-click selects without replacing the selection.
                // Shift-drag still pans once the pointer passes the drag
                // threshold in the primary-down block below.
                self.press_start = Some(input.pointer);
            } else if input.modifiers.alt {
                self.press_start = None;
                self.primary_orbit_drag = Some(input.pointer);
            } else if let Some(id) = selected_node_id(world)
                && let Some(constraint) = gizmo_hit(
                    world,
                    &viewport,
                    input.pointer,
                    self.tool,
                    self.orientation,
                    self.pose().1,
                )
            {
                self.start_scene_drag(
                    world,
                    &id,
                    input,
                    Self::tool_mode(self.tool),
                    constraint,
                    false,
                );
            } else if let Some(id) = pick_entity(world, &viewport, input.pointer) {
                select_id(world, &id);
                self.start_scene_drag(
                    world,
                    &id,
                    input,
                    Self::tool_mode(self.tool),
                    DragConstraint::Free,
                    false,
                );
            } else {
                self.press_start = Some(input.pointer);
            }
        }
        if input.secondary_pressed && inside {
            self.orbit_drag = Some(input.pointer);
        }
        if input.primary_down {
            if self.scene_drag.is_some() {
                let _ = self.update_scene_drag(world, &viewport, input);
                self.refresh_active_hud();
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
        if input.middle_down
            && let Some(last) = self.middle_pan_drag
        {
            self.pan(input.pointer.x - last.x, input.pointer.y - last.y);
            self.middle_pan_drag = Some(input.pointer);
        }
        if input.secondary_down
            && let Some(last) = self.orbit_drag
        {
            self.orbit_by_drag(last, input.pointer);
            self.orbit_drag = Some(input.pointer);
        }
        if input.primary_down
            && let Some(last) = self.primary_orbit_drag
        {
            self.orbit_by_drag(last, input.pointer);
            self.primary_orbit_drag = Some(input.pointer);
        }
        if input.primary_released {
            self.primary_orbit_drag = None;
            if self.scene_drag.is_some() {
                let _ = self.update_scene_drag(world, &viewport, input);
                if let Some(drag) = self.scene_drag.take() {
                    let text = drag_hud_text(&drag);
                    commit_scene_drag(world, &drag);
                    if drag.moved {
                        self.set_hud(text, HudTone::Committed, Some(Duration::from_millis(600)));
                    } else if self.hud.as_ref().is_some_and(|hud| hud.until.is_none()) {
                        self.hud = None;
                    }
                    self.press_start = None;
                    self.pan_drag = None;
                    return Some(ViewportPick::Entity(drag.id));
                }
            }
            let click = self.press_start.take();
            self.pan_drag = None;
            if let Some(point) = click {
                return Some(select_at(world, &viewport, point, input.modifiers));
            }
        }
        if input.middle_released {
            self.middle_pan_drag = None;
        }
        if input.secondary_released {
            self.orbit_drag = None;
        }
        None
    }

    /// Hides the direct transform gizmo without touching scene previews.
    pub fn hide_transform_gizmo(&self, world: &mut World) {
        hide_gizmo(world);
    }

    /// Projects the selected entity or light into the viewport marker,
    /// publishes accent outlines around every selected object, and refreshes
    /// the always-on source markers and transform gizmo lines.
    pub fn update_marker(&self, world: &mut World, marker_id: &str) {
        crate::markers::ensure_source_marker_resources(world);
        let Some(handle) = UiHandle::find(world, &UiId::from(marker_id)) else {
            clear_selection_outline(world);
            publish_editor_lines(world, Vec::new());
            return;
        };
        let viewport = world
            .get_resource::<UiViewportRect>()
            .map(|viewport| *viewport)
            .unwrap_or_default()
            .rect();
        let Some(viewport) = viewport else {
            clear_selection_outline(world);
            set_marker_visible(world, &handle, false);
            publish_editor_lines(world, Vec::new());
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
        if let Some(parent_id) = parent.as_ref() {
            ignit_ui::reparent(world, &handle.id, parent_id);
        }
        let Some(view_projection) = ({
            world.get_resource::<ActiveCamera>().and_then(|active| {
                let store = world.get_resource::<CameraStore>()?;
                let camera = store.get(active.0.index)?.clone();
                let camera = camera.read().ok()?;
                Some(*camera.perspective_view_projection_matrix())
            })
        }) else {
            clear_selection_outline(world);
            set_marker_visible(world, &handle, false);
            publish_editor_lines(world, Vec::new());
            return;
        };
        publish_selection_outline(
            world,
            selection_outline_segments(world, &viewport, &view_projection),
        );
        let Some(position) = selected_position(world) else {
            set_marker_visible(world, &handle, false);
            publish_editor_lines(world, Vec::new());
            return;
        };
        let clip = view_projection * Vector4::new(position.x, position.y, position.z, 1.0);
        if clip.w <= 0.0 {
            set_marker_visible(world, &handle, false);
            publish_editor_lines(world, Vec::new());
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
        let transform_lines = if let Some(id) = selected_node_id(world)
            && let Some(transform) = selected_transform(world, &id)
        {
            let axes = orientation_axes(self.orientation, transform.rotation, self.pose().1);
            build_gizmo_lines(
                world,
                transform.position_point(),
                self.tool,
                &axes,
                self.hover_constraint,
                self.scene_drag.as_ref().map(|drag| drag.constraint),
            )
        } else {
            Vec::new()
        };
        publish_editor_lines(world, transform_lines);
    }
}

fn update_preview_instance(
    world: &mut World,
    entity: Entity,
    instance: ulid::Ulid,
    transform: ignit_math::Transform,
    local_transform: ignit_math::Transform,
) {
    // Host entities that already participate in the transform hierarchy keep
    // their identity instance and update the local node transform instead;
    // otherwise the node global would be applied twice.
    let uses_hierarchy = world
        .get_component_store::<LocalTransform>()
        .is_some_and(|store| store.get_component(entity.index).is_some());
    if uses_hierarchy {
        let changed = world
            .get_component_store::<LocalTransform>()
            .and_then(|store| store.get_component(entity.index).copied())
            .is_none_or(|current| !transforms_match(&current.0, &local_transform));
        if changed {
            let _ = world.attach_component(&entity, LocalTransform(local_transform));
            let _ = world.attach_component(&entity, ModelDirty(true));
        }
        return;
    }

    let mut instances = world
        .get_component_store::<ModelInstances>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .unwrap_or_default();
    if instances
        .0
        .get(&instance)
        .is_some_and(|current| transforms_match(current, &transform))
    {
        return;
    }
    instances.0.insert(instance, transform);
    let _ = world.attach_component(&entity, instances);
    let _ = world.attach_component(&entity, ModelDirty(true));
}

fn find_existing_model(
    world: &World,
    mesh: &std::sync::Arc<ignit_mesh::MeshDescriptor>,
    material: &std::sync::Arc<ignit_material_shader::MaterialShaderDescriptor>,
    transform: &ignit_math::Transform,
    claimed: &HashSet<Entity>,
) -> Option<(Entity, ulid::Ulid)> {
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
        let global = world
            .get_component_store::<GlobalTransform>()
            .and_then(|store| store.get_component(entity.index).copied());
        if let Some((ulid, _)) = instances.0.iter().find(|(_, instance)| {
            let effective = match global {
                Some(global) => {
                    ignit_math::Transform::from_matrix(global.matrix() * instance.to_matrix())
                }
                None => **instance,
            };
            transforms_match(&effective, transform)
        }) {
            return Some((entity, *ulid));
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

fn selected_node_id(world: &World) -> Option<String> {
    let shell = world.get_resource::<EditorShell>()?;
    let id = shell.selection().primary()?.to_string();
    selected_transform(world, &id).map(|_| id)
}

const GIZMO_RING_SEGMENTS: usize = 48;
/// Screen-space radius of the selection ring drawn around selected lights.
const SELECTION_LIGHT_RING_PX: f32 = 10.0;
/// Number of segments used for the selected-light ring.
const SELECTION_LIGHT_RING_SEGMENTS: usize = 16;

fn camera_position(world: &World) -> Option<Point3<f32>> {
    let active = world.get_resource::<ActiveCamera>()?;
    let store = world.get_resource::<CameraStore>()?;
    let camera = store.get(active.0.index)?;
    let guard = camera.read().ok()?;
    Some(guard.position())
}

fn gizmo_length(camera_position: Point3<f32>, origin: Point3<f32>) -> f32 {
    ((camera_position - origin).magnitude() * 0.18).clamp(0.35, 80.0)
}

fn perpendicular_basis(normal: Vector3<f32>) -> (Vector3<f32>, Vector3<f32>) {
    let normal = normal.normalize();
    let seed = if normal.y.abs() < 0.9 {
        Vector3::unit_y()
    } else {
        Vector3::unit_x()
    };
    let u = normal.cross(seed).normalize();
    let v = normal.cross(u).normalize();
    (u, v)
}

fn ring_points_world(
    origin: Point3<f32>,
    radius: f32,
    normal: Vector3<f32>,
    segments: usize,
) -> Vec<Point3<f32>> {
    let (u, v) = perpendicular_basis(normal);
    let step = std::f32::consts::TAU / segments.max(1) as f32;
    (0..=segments)
        .map(|index| {
            let angle = index as f32 * step;
            origin + (u * angle.cos() + v * angle.sin()) * radius
        })
        .collect()
}

fn point_segment_distance(point: UiPoint, a: UiPoint, b: UiPoint) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 < 1.0e-5 {
        return ((point.x - a.x).powi(2) + (point.y - a.y).powi(2)).sqrt();
    }
    let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let px = a.x + dx * t;
    let py = a.y + dy * t;
    ((point.x - px).powi(2) + (point.y - py).powi(2)).sqrt()
}

fn projected_polyline_distance(
    world: &World,
    viewport: &UiRect,
    pointer: UiPoint,
    points: &[Point3<f32>],
) -> Option<f32> {
    let projected: Vec<UiPoint> = points
        .iter()
        .filter_map(|point| project_world_point(world, viewport, *point))
        .collect();
    if projected.len() < 2 {
        return None;
    }
    let mut best = f32::INFINITY;
    for pair in projected.windows(2) {
        best = best.min(point_segment_distance(pointer, pair[0], pair[1]));
    }
    best.is_finite().then_some(best)
}

fn plane_handle_corners(
    origin: Point3<f32>,
    length: f32,
    normal_index: u8,
    axes: &[Vector3<f32>; 3],
) -> [Point3<f32>; 4] {
    let (u, v) = match normal_index {
        0 => (axes[1], axes[2]),
        1 => (axes[0], axes[2]),
        _ => (axes[0], axes[1]),
    };
    let near = length * 0.22;
    let far = length * 0.38;
    [
        origin + u * near + v * near,
        origin + u * far + v * near,
        origin + u * far + v * far,
        origin + u * near + v * far,
    ]
}

fn screen_quad_contains(
    world: &World,
    viewport: &UiRect,
    pointer: UiPoint,
    corners: [Point3<f32>; 4],
    margin: f32,
) -> bool {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in corners {
        let Some(point) = project_world_point(world, viewport, corner) else {
            return false;
        };
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    pointer.x >= min_x - margin
        && pointer.x <= max_x + margin
        && pointer.y >= min_y - margin
        && pointer.y <= max_y + margin
}

fn gizmo_hit(
    world: &World,
    viewport: &UiRect,
    pointer: UiPoint,
    tool: SceneTransformTool,
    orientation: TransformOrientation,
    camera_rotation: Quaternion<f32>,
) -> Option<DragConstraint> {
    let id = selected_node_id(world)?;
    let base = selected_transform(world, &id)?;
    let origin = base.position_point();
    let camera_pos = camera_position(world)?;
    let length = gizmo_length(camera_pos, origin);
    let axes = orientation_axes(orientation, base.rotation, camera_rotation);
    match tool {
        SceneTransformTool::Rotate => {
            let view_normal = (origin - camera_pos).normalize();
            let radius = length * 0.9;
            let mut best: Option<(f32, DragConstraint)> = None;
            for (index, normal) in [axes[0], axes[1], axes[2], view_normal]
                .into_iter()
                .enumerate()
            {
                let constraint = if index == 3 {
                    DragConstraint::Free
                } else {
                    DragConstraint::Axis(index as u8)
                };
                let points = ring_points_world(
                    origin,
                    if index == 3 { radius * 1.16 } else { radius },
                    normal,
                    GIZMO_RING_SEGMENTS,
                );
                if let Some(distance) =
                    projected_polyline_distance(world, viewport, pointer, &points)
                    && distance <= 9.0
                    && best.is_none_or(|(best, _)| distance < best)
                {
                    best = Some((distance, constraint));
                }
            }
            if let Some((_, constraint)) = best {
                return Some(constraint);
            }
            if let Some(center) = project_world_point(world, viewport, origin)
                && (pointer.x - center.x).powi(2) + (pointer.y - center.y).powi(2) <= 12.0 * 12.0
            {
                return Some(DragConstraint::Free);
            }
            None
        }
        SceneTransformTool::Move | SceneTransformTool::Scale => {
            for normal_index in 0..3u8 {
                let corners = plane_handle_corners(origin, length, normal_index, &axes);
                if screen_quad_contains(world, viewport, pointer, corners, 7.0) {
                    return Some(DragConstraint::Plane(normal_index));
                }
            }
            let screen_origin = project_world_point(world, viewport, origin)?;
            let mut best: Option<(f32, u8)> = None;
            for index in 0..3u8 {
                let axis = axes[index as usize];
                let Some(endpoint) = project_world_point(world, viewport, origin + axis * length)
                else {
                    continue;
                };
                let distance = point_segment_distance(pointer, screen_origin, endpoint);
                if distance <= 10.0 && best.is_none_or(|(best, _)| distance < best) {
                    best = Some((distance, index));
                }
            }
            if let Some((_, index)) = best {
                return Some(DragConstraint::Axis(index));
            }
            if (pointer.x - screen_origin.x).powi(2) + (pointer.y - screen_origin.y).powi(2)
                <= 12.0 * 12.0
            {
                return Some(DragConstraint::Free);
            }
            None
        }
    }
}

fn push_gizmo_line(
    lines: &mut Vec<[f32; 6]>,
    start: Point3<f32>,
    end: Point3<f32>,
    color: [f32; 3],
) {
    let direction = end - start;
    if direction.magnitude2() < 1.0e-10 {
        return;
    }
    lines.push([start.x, start.y, start.z, color[0], color[1], color[2]]);
    lines.push([end.x, end.y, end.z, color[0], color[1], color[2]]);
}

fn set_gizmo_lines(world: &mut World, lines: Vec<[f32; 6]>) {
    if let Some(mut resource) = world.get_resource_mut::<SceneGizmoLines>() {
        resource.set(lines);
    } else {
        world.insert_resource(SceneGizmoLines { lines });
    }
}

fn publish_editor_lines(world: &mut World, transform_lines: Vec<[f32; 6]>) {
    set_gizmo_lines(world, transform_lines);
    crate::markers::publish_source_overlay(world);
}

fn hide_gizmo(world: &mut World) {
    set_gizmo_lines(world, Vec::new());
    clear_selection_outline(world);
    crate::markers::clear_source_overlay(world);
}

fn build_gizmo_lines(
    world: &World,
    origin: Point3<f32>,
    tool: SceneTransformTool,
    axes: &[Vector3<f32>; 3],
    hovered: Option<(SceneTransformTool, DragConstraint)>,
    active: Option<DragConstraint>,
) -> Vec<[f32; 6]> {
    let Some(camera_pos) = camera_position(world) else {
        return Vec::new();
    };
    let length = gizmo_length(camera_pos, origin);
    let view = (origin - camera_pos).normalize();
    let hovered = hovered
        .filter(|(hovered_tool, _)| *hovered_tool == tool)
        .map(|(_, c)| c);
    let color_for = |constraint: DragConstraint, base: [f32; 3]| -> [f32; 3] {
        if active == Some(constraint) {
            [1.0, 0.85, 0.15]
        } else if hovered == Some(constraint) {
            [1.0, 0.96, 0.65]
        } else {
            base
        }
    };
    let axis_colors = [[0.95, 0.25, 0.25], [0.25, 0.9, 0.3], [0.3, 0.55, 1.0]];
    let mut lines = Vec::new();
    match tool {
        SceneTransformTool::Rotate => {
            let radius = length * 0.9;
            for index in 0..3u8 {
                let constraint = DragConstraint::Axis(index);
                let color = color_for(constraint, axis_colors[index as usize]);
                let points =
                    ring_points_world(origin, radius, axes[index as usize], GIZMO_RING_SEGMENTS);
                for pair in points.windows(2) {
                    push_gizmo_line(&mut lines, pair[0], pair[1], color);
                }
            }
            let color = color_for(DragConstraint::Free, [0.9, 0.9, 0.95]);
            let points = ring_points_world(origin, radius * 1.16, view, GIZMO_RING_SEGMENTS);
            for pair in points.windows(2) {
                push_gizmo_line(&mut lines, pair[0], pair[1], color);
            }
        }
        SceneTransformTool::Move | SceneTransformTool::Scale => {
            for index in 0..3u8 {
                let axis = axes[index as usize];
                let constraint = DragConstraint::Axis(index);
                let color = color_for(constraint, axis_colors[index as usize]);
                let endpoint = origin + axis * length;
                push_gizmo_line(&mut lines, origin, endpoint, color);
                if matches!(tool, SceneTransformTool::Move) {
                    let mut perp = axis.cross(view);
                    if perp.magnitude2() < 1.0e-5 {
                        perp = perpendicular_basis(axis).0;
                    } else {
                        perp = perp.normalize();
                    }
                    let base = endpoint - axis * (length * 0.14);
                    let wing = length * 0.06;
                    push_gizmo_line(&mut lines, endpoint, base + perp * wing, color);
                    push_gizmo_line(&mut lines, endpoint, base - perp * wing, color);
                } else {
                    let (u, v) = perpendicular_basis(axis);
                    let size = length * 0.055;
                    let c0 = endpoint + (u + v) * size;
                    let c1 = endpoint + (-u + v) * size;
                    let c2 = endpoint + (-u - v) * size;
                    let c3 = endpoint + (u - v) * size;
                    push_gizmo_line(&mut lines, c0, c1, color);
                    push_gizmo_line(&mut lines, c1, c2, color);
                    push_gizmo_line(&mut lines, c2, c3, color);
                    push_gizmo_line(&mut lines, c3, c0, color);
                }
            }
            for normal_index in 0..3u8 {
                let constraint = DragConstraint::Plane(normal_index);
                let base_color = match normal_index {
                    0 => [0.55, 0.25, 0.25],
                    1 => [0.25, 0.55, 0.3],
                    _ => [0.25, 0.35, 0.65],
                };
                let color = color_for(constraint, base_color);
                let [c0, c1, c2, c3] = plane_handle_corners(origin, length, normal_index, axes);
                push_gizmo_line(&mut lines, c0, c1, color);
                push_gizmo_line(&mut lines, c1, c2, color);
                push_gizmo_line(&mut lines, c2, c3, color);
                push_gizmo_line(&mut lines, c3, c0, color);
            }
            let color = color_for(DragConstraint::Free, [0.95, 0.9, 0.35]);
            let (u, v) = perpendicular_basis(view);
            let size = length * 0.055;
            let c0 = origin + (u + v) * size;
            let c1 = origin + (-u + v) * size;
            let c2 = origin + (-u - v) * size;
            let c3 = origin + (u - v) * size;
            push_gizmo_line(&mut lines, c0, c1, color);
            push_gizmo_line(&mut lines, c1, c2, color);
            push_gizmo_line(&mut lines, c2, c3, color);
            push_gizmo_line(&mut lines, c3, c0, color);
        }
    }
    lines
}

fn modal_numeric_default(mode: SceneDragMode) -> f32 {
    match mode {
        SceneDragMode::Scale => 1.0,
        SceneDragMode::Move | SceneDragMode::Rotate => 0.0,
    }
}

fn modal_numeric_step(mode: SceneDragMode, boost: bool) -> f32 {
    match mode {
        SceneDragMode::Move => {
            if boost {
                1.0
            } else {
                0.1
            }
        }
        SceneDragMode::Rotate => {
            if boost {
                15.0
            } else {
                1.0
            }
        }
        SceneDragMode::Scale => {
            if boost {
                0.25
            } else {
                0.05
            }
        }
    }
}

fn format_modal_numeric(value: f32) -> String {
    let rounded = (value as f64 * 1000.0).round() / 1000.0;
    let mut text = format!("{rounded:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" || text.is_empty() {
        "0".to_string()
    } else {
        text
    }
}

fn nudge_modal_numeric(drag: &mut SceneDrag, direction: f32, boost: bool) {
    let current = drag
        .numeric
        .parse::<f32>()
        .unwrap_or_else(|_| modal_numeric_default(drag.mode));
    let step = modal_numeric_step(drag.mode, boost);
    let mut next = current + direction * step;
    if drag.mode == SceneDragMode::Scale {
        next = next.clamp(0.02, 100.0);
    }
    drag.numeric = format_modal_numeric(next);
}

fn drag_hud_text(drag: &SceneDrag) -> String {
    let mut text = String::new();
    if drag.modal {
        text.push(match drag.mode {
            SceneDragMode::Move => 'G',
            SceneDragMode::Rotate => 'R',
            SceneDragMode::Scale => 'S',
        });
    } else {
        text.push_str(match drag.mode {
            SceneDragMode::Move => "Move",
            SceneDragMode::Rotate => "Rotate",
            SceneDragMode::Scale => "Scale",
        });
    }
    match drag.constraint {
        DragConstraint::Free => {}
        DragConstraint::Axis(index) => {
            if !drag.modal {
                text.push(' ');
            }
            text.push(match index {
                0 => 'X',
                1 => 'Y',
                _ => 'Z',
            });
        }
        DragConstraint::Plane(index) => {
            if !drag.modal {
                text.push(' ');
            }
            text.push_str(match index {
                0 => "YZ",
                1 => "XZ",
                _ => "XY",
            });
        }
    }
    if !drag.numeric.is_empty() {
        if !drag.modal {
            text.push(' ');
        }
        text.push_str(&drag.numeric);
        if matches!(drag.mode, SceneDragMode::Rotate) {
            text.push('°');
        }
    }
    text
}

fn select_at(
    world: &mut World,
    viewport: &UiRect,
    point: UiPoint,
    modifiers: UiModifiers,
) -> ViewportPick {
    let picked = pick_entity(world, viewport, point);
    select_pick(world, picked.as_deref(), modifiers)
}

fn select_pick(world: &mut World, picked: Option<&str>, modifiers: UiModifiers) -> ViewportPick {
    let Some(id) = picked else {
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.select(ignit_editor::Selection::none());
        }
        return ViewportPick::Empty;
    };
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return ViewportPick::Entity(id.to_string());
    };
    let ctrl = modifiers.ctrl || modifiers.super_key;
    let next = if ctrl {
        let mut selection = shell.selection();
        selection.toggle(id.to_string());
        selection
    } else if modifiers.shift {
        let mut selection = shell.selection();
        selection.set_primary(Some(id.to_string()));
        selection
    } else {
        ignit_editor::Selection::single(id.to_string())
    };
    shell.select(next);
    if shell.selection().is_empty() {
        ViewportPick::Empty
    } else {
        ViewportPick::Entity(id.to_string())
    }
}

#[derive(Clone, Copy)]
struct SelectedTransform {
    position: Vector3<f32>,
    rotation: Quaternion<f32>,
    scale: Vector3<f32>,
}

impl SelectedTransform {
    fn position_point(&self) -> Point3<f32> {
        Point3::new(self.position.x, self.position.y, self.position.z)
    }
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
    selected_transform_for_id(document, id)
}

fn selected_transform_for_id(
    document: &SceneEditorDocument,
    id: &str,
) -> Option<SelectedTransform> {
    let t = document.transform_for_id(id)?;
    Some(SelectedTransform {
        position: Vector3::new(t.position[0], t.position[1], t.position[2]),
        rotation: transform_quaternion(t.rotation),
        scale: Vector3::new(t.scale[0], t.scale[1], t.scale[2]),
    })
}

fn selected_drag_targets(
    world: &World,
    fallback_id: &str,
    fallback: SelectedTransform,
) -> Vec<DragTarget> {
    let targets = world
        .get_resource::<EditorShell>()
        .and_then(|shell| {
            let document = shell
                .active_document()?
                .as_any()
                .downcast_ref::<SceneEditorDocument>()?;
            Some(
                document
                    .selected_transform_targets()
                    .into_iter()
                    .map(|(id, transform)| DragTarget {
                        id,
                        position: Vector3::new(
                            transform.position[0],
                            transform.position[1],
                            transform.position[2],
                        ),
                        rotation: transform_quaternion(transform.rotation),
                        scale: Vector3::new(
                            transform.scale[0],
                            transform.scale[1],
                            transform.scale[2],
                        ),
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    if targets.is_empty() {
        vec![DragTarget {
            id: fallback_id.to_string(),
            position: fallback.position,
            rotation: fallback.rotation,
            scale: fallback.scale,
        }]
    } else {
        targets
    }
}

fn apply_drag_transforms(
    world: &mut World,
    drag: &SceneDrag,
    update: impl Fn(&DragTarget, &mut TransformDef),
) -> bool {
    let targets = if drag.targets.is_empty() {
        vec![DragTarget {
            id: drag.id.clone(),
            position: Vector3::new(
                drag.base_position.x,
                drag.base_position.y,
                drag.base_position.z,
            ),
            rotation: drag.base_rotation,
            scale: drag.base_scale,
        }]
    } else {
        drag.targets.clone()
    };
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return false;
    };
    shell.begin_edit();
    let Some(document) = shell
        .active_document_mut()
        .and_then(|document| document.as_any_mut().downcast_mut::<SceneEditorDocument>())
    else {
        return false;
    };
    let mut updates = Vec::with_capacity(targets.len());
    for target in &targets {
        let Some(current) = document.transform_for_id(&target.id) else {
            continue;
        };
        let mut transform = current.clone();
        update(target, &mut transform);
        let normalized = transform_quaternion(transform.rotation).normalize();
        transform.rotation = [normalized.s, normalized.v.x, normalized.v.y, normalized.v.z];
        updates.push((target.id.clone(), transform));
    }
    document.set_selected_transforms(&updates)
}

/// Builds a quaternion from the scene document's `[w, x, y, z]` rotation
/// layout.
fn transform_quaternion(rotation: [f32; 4]) -> Quaternion<f32> {
    Quaternion::new(rotation[0], rotation[1], rotation[2], rotation[3])
}

fn apply_scene_drag_move(world: &mut World, drag: &SceneDrag, position: Point3<f32>) -> bool {
    let delta = position - drag.base_position;
    let delta = Vector3::new(delta.x, delta.y, delta.z);
    apply_drag_transforms(world, drag, |target, transform| {
        let next = target.position + delta;
        transform.position = [next.x, next.y, next.z];
    })
}

fn apply_scene_drag_rotation(
    world: &mut World,
    drag: &SceneDrag,
    rotation: Quaternion<f32>,
) -> bool {
    let delta = (rotation * drag.base_rotation.conjugate()).normalize();
    apply_drag_transforms(world, drag, |target, transform| {
        let next = (delta * target.rotation).normalize();
        transform.rotation = [next.s, next.v.x, next.v.y, next.v.z];
    })
}

fn apply_scene_drag_scale(
    world: &mut World,
    drag: &SceneDrag,
    factor: f32,
    constraint: DragConstraint,
    axes: [Vector3<f32>; 3],
) -> bool {
    let factor = factor.clamp(0.02, 100.0);
    apply_drag_transforms(world, drag, |target, transform| {
        let scale = match constraint {
            DragConstraint::Free => Vector3::new(
                target.scale.x * factor.abs().max(0.02),
                target.scale.y * factor.abs().max(0.02),
                target.scale.z * factor.abs().max(0.02),
            ),
            DragConstraint::Axis(index) => {
                scale_along_world_axis(target.scale, target.rotation, axes[index as usize], factor)
            }
            DragConstraint::Plane(index) => {
                scale_in_world_plane(target.scale, target.rotation, axes[index as usize], factor)
            }
        };
        transform.scale = [scale.x, scale.y, scale.z];
    })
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

fn screen_plane_delta(
    world: &World,
    viewport: &UiRect,
    origin: Point3<f32>,
    right: Vector3<f32>,
    up: Vector3<f32>,
    dx: f32,
    dy: f32,
) -> Option<Vector3<f32>> {
    let p0 = project_world_point(world, viewport, origin)?;
    let pr = project_world_point(world, viewport, origin + right)?;
    let pu = project_world_point(world, viewport, origin + up)?;
    let ax = pr.x - p0.x;
    let ay = pr.y - p0.y;
    let bx = pu.x - p0.x;
    let by = pu.y - p0.y;
    let det = ax * by - ay * bx;
    if det.abs() < 1.0e-4 {
        return None;
    }
    let s = (dx * by - dy * bx) / det;
    let t = (ax * dy - ay * dx) / det;
    Some(right * s + up * t)
}

fn screen_axis_per_world(
    world: &World,
    viewport: &UiRect,
    origin: Point3<f32>,
    axis: Vector3<f32>,
) -> Option<(f32, f32)> {
    const EPS: f32 = 0.01;
    let p0 = project_world_point(world, viewport, origin)?;
    let p1 = project_world_point(world, viewport, origin + axis * EPS)?;
    Some(((p1.x - p0.x) / EPS, (p1.y - p0.y) / EPS))
}

fn screen_axis_direction(
    world: &World,
    viewport: &UiRect,
    origin: Point3<f32>,
    axis: Vector3<f32>,
) -> Vector3<f32> {
    let Some(a) = project_world_point(world, viewport, origin) else {
        return Vector3::new(1.0, 0.0, 0.0);
    };
    let Some(b) = project_world_point(world, viewport, origin + axis * 0.1) else {
        return Vector3::new(1.0, 0.0, 0.0);
    };
    let d = Vector3::new(b.x - a.x, b.y - a.y, 0.0);
    if d.magnitude2() < 1.0e-4 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        d.normalize()
    }
}

fn project_world_point(world: &World, viewport: &UiRect, point: Point3<f32>) -> Option<UiPoint> {
    let camera = {
        let active = world.get_resource::<ActiveCamera>()?;
        let store = world.get_resource::<CameraStore>()?;
        store.get(active.0.index)?.clone()
    };
    let camera = camera.read().ok()?;
    let clip =
        *camera.perspective_view_projection_matrix() * Vector4::new(point.x, point.y, point.z, 1.0);
    if clip.w <= 0.0 {
        return None;
    }
    let ndc = Vector3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
    Some(UiPoint::new(
        viewport.x + (ndc.x * 0.5 + 0.5) * viewport.width,
        viewport.y + (0.5 - ndc.y * 0.5) * viewport.height,
    ))
}

fn select_id(world: &mut World, id: &str) {
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.select_one(id.to_string());
    }
}

fn selection_modifiers(modifiers: UiModifiers) -> bool {
    modifiers.shift || modifiers.ctrl || modifiers.super_key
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
    let bounds = world.get_resource::<SceneModelPickBounds>()?;
    raycast_targets_in(Some(world), &bounds, origin, direction)
}

#[cfg(test)]
fn raycast_targets(
    bounds: &SceneModelPickBounds,
    origin: Point3<f32>,
    direction: Vector3<f32>,
) -> Option<String> {
    raycast_targets_in(None, bounds, origin, direction)
}

fn raycast_targets_in(
    world: Option<&World>,
    bounds: &SceneModelPickBounds,
    origin: Point3<f32>,
    direction: Vector3<f32>,
) -> Option<String> {
    let mut best: Option<(f32, String)> = None;
    for target in &bounds.0 {
        let mut nearest = f32::INFINITY;
        for part in &target.parts {
            let transforms = resolved_part_transforms(world, target, part);
            for transform in &transforms {
                let Some(inverse) = transform.to_matrix().invert() else {
                    continue;
                };
                let local_origin = inverse * Vector4::new(origin.x, origin.y, origin.z, 1.0);
                let local_direction =
                    inverse * Vector4::new(direction.x, direction.y, direction.z, 0.0);
                let local_origin = Vector3::new(local_origin.x, local_origin.y, local_origin.z);
                let local_direction =
                    Vector3::new(local_direction.x, local_direction.y, local_direction.z);
                if ray_aabb(
                    local_origin,
                    local_direction,
                    part.local_min,
                    part.local_max,
                )
                .is_none()
                {
                    continue;
                }
                if let Some(t) = ray_mesh(local_origin, local_direction, &part.mesh)
                    && t < nearest
                {
                    nearest = t;
                }
            }
        }
        if nearest.is_finite() && best.as_ref().is_none_or(|(best_t, _)| nearest < *best_t) {
            best = Some((nearest, target.id.clone()));
        }
    }
    best.map(|(_, id)| id)
}

fn ray_mesh(
    origin: Vector3<f32>,
    direction: Vector3<f32>,
    mesh: &ignit_mesh::MeshDescriptor,
) -> Option<f32> {
    let mut best: Option<f32> = None;
    for indices in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = *indices;
        let Some(va) = mesh.vertices.get(a as usize) else {
            continue;
        };
        let Some(vb) = mesh.vertices.get(b as usize) else {
            continue;
        };
        let Some(vc) = mesh.vertices.get(c as usize) else {
            continue;
        };
        if let Some(t) = ray_triangle(origin, direction, va.position, vb.position, vc.position)
            && best.is_none_or(|best_t| t < best_t)
        {
            best = Some(t);
        }
    }
    best
}

fn ray_triangle(
    origin: Vector3<f32>,
    direction: Vector3<f32>,
    a: Vector3<f32>,
    b: Vector3<f32>,
    c: Vector3<f32>,
) -> Option<f32> {
    const EPSILON: f32 = 1.0e-7;
    let edge1 = b - a;
    let edge2 = c - a;
    let pvec = direction.cross(edge2);
    let determinant = edge1.dot(pvec);
    if determinant.abs() < EPSILON {
        return None;
    }
    let inverse = 1.0 / determinant;
    let tvec = origin - a;
    let u = tvec.dot(pvec) * inverse;
    if u < -EPSILON || u > 1.0 + EPSILON {
        return None;
    }
    let qvec = tvec.cross(edge1);
    let v = direction.dot(qvec) * inverse;
    if v < -EPSILON || u + v > 1.0 + EPSILON {
        return None;
    }
    let t = edge2.dot(qvec) * inverse;
    (t > 1.0e-4).then_some(t)
}

fn material_lists_ptr_eq(
    left: &[Arc<MaterialShaderDescriptor>],
    right: &[Arc<MaterialShaderDescriptor>],
) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| Arc::ptr_eq(left, right))
}

fn apply_adopted_materials(
    world: &mut World,
    part: &PreviewAssetPart,
    materials: &[Arc<MaterialShaderDescriptor>],
) {
    if part.owned
        || part
            .original_materials
            .as_deref()
            .is_some_and(|original| material_lists_ptr_eq(original, materials))
    {
        return;
    }
    let Some(mut descriptor) = world
        .get_component_store::<ModelDescriptor>()
        .and_then(|store| store.get_component(part.entity.index).cloned())
    else {
        return;
    };
    descriptor.materials = materials.to_vec();
    let _ = world.attach_component(&part.entity, descriptor);
    let _ = world.attach_component(&part.entity, ModelDirty(true));
}

fn restore_adopted_materials(world: &mut World, part: &PreviewAssetPart) {
    let Some(original) = part.original_materials.as_deref() else {
        return;
    };
    apply_adopted_materials(world, part, original);
}

fn apply_asset_transform(world: &mut World, part: &PreviewAssetPart, placement: &MathTransform) {
    let mut changed = false;
    if part.owned {
        if part.instance_ids.len() != part.local_transforms.len() {
            return;
        }
        let mut instances = world
            .get_component_store::<ModelInstances>()
            .and_then(|store| store.get_component(part.entity.index).cloned())
            .unwrap_or_default();
        for (ulid, local) in part.instance_ids.iter().zip(&part.local_transforms) {
            let transform = MathTransform::from_matrix(placement.to_matrix() * local.to_matrix());
            if instances
                .0
                .get(ulid)
                .is_none_or(|current| !transforms_match(current, &transform))
            {
                instances.0.insert(*ulid, transform);
                changed = true;
            }
        }
        if changed {
            let _ = world.attach_component(&part.entity, instances);
        }
    } else if !part.adopted.is_empty() {
        let Some(mut instances) = world
            .get_component_store::<ModelInstances>()
            .and_then(|store| store.get_component(part.entity.index).cloned())
        else {
            return;
        };
        for (ulid, local) in &part.adopted {
            let transform = MathTransform::from_matrix(placement.to_matrix() * local.to_matrix());
            if instances
                .0
                .get(ulid)
                .is_none_or(|current| !transforms_match(current, &transform))
            {
                instances.0.insert(*ulid, transform);
                changed = true;
            }
        }
        if changed {
            let _ = world.attach_component(&part.entity, instances);
        }
    } else {
        return;
    }
    if changed {
        let _ = world.attach_component(&part.entity, ModelDirty(true));
    }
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

fn object_focus(
    world: &World,
    document: &SceneEditorDocument,
    id: &str,
) -> Option<(Point3<f32>, f32)> {
    if let Some(entity) = document
        .scene()
        .entities
        .iter()
        .find(|entity| entity.id.as_deref() == Some(id))
    {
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
    if let Some(model) = document
        .scene()
        .models
        .iter()
        .find(|model| model.id.as_deref() == Some(id))
    {
        if let Some((center, radius)) = model_focus(world, model.id.as_deref()) {
            return Some((center, radius.max(0.25)));
        }
        let effective = model.effective_transform();
        return Some((
            Point3::new(
                effective.position[0],
                effective.position[1],
                effective.position[2],
            ),
            1.0,
        ));
    }
    if let Some(light) = document
        .scene()
        .lights
        .iter()
        .find(|light| light.id.as_deref() == Some(id))
    {
        return Some((
            Point3::new(light.position[0], light.position[1], light.position[2]),
            1.0,
        ));
    }
    None
}

fn selected_focus(world: &World) -> Option<(Point3<f32>, f32)> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    let selection = shell.selection();
    let mut bounds: Option<(Point3<f32>, Point3<f32>)> = None;
    let mut first = None;
    let mut focusable = 0usize;
    for id in selection.ids() {
        let Some((center, radius)) = object_focus(world, document, id) else {
            continue;
        };
        focusable += 1;
        if first.is_none() {
            first = Some((center, radius));
        }
        let extent = Vector3::new(radius, radius, radius);
        let min = center - extent;
        let max = center + extent;
        bounds = Some(match bounds {
            Some((min_so_far, max_so_far)) => (
                Point3::new(
                    min_so_far.x.min(min.x),
                    min_so_far.y.min(min.y),
                    min_so_far.z.min(min.z),
                ),
                Point3::new(
                    max_so_far.x.max(max.x),
                    max_so_far.y.max(max.y),
                    max_so_far.z.max(max.z),
                ),
            ),
            None => (min, max),
        });
    }
    if focusable <= 1 {
        return first;
    }
    let (min, max) = bounds?;
    let center = Point3::new(
        (min.x + max.x) * 0.5,
        (min.y + max.y) * 0.5,
        (min.z + max.z) * 0.5,
    );
    let radius = (max - min).magnitude() * 0.5;
    Some((center, radius.max(0.25)))
}

fn object_position(world: &World, document: &SceneEditorDocument, id: &str) -> Option<Point3<f32>> {
    if let Some(entity) = document
        .scene()
        .entities
        .iter()
        .find(|entity| entity.id.as_deref() == Some(id))
    {
        return Some(Point3::new(
            entity.transform.position[0],
            entity.transform.position[1],
            entity.transform.position[2],
        ));
    }
    if let Some(model) = document
        .scene()
        .models
        .iter()
        .find(|model| model.id.as_deref() == Some(id))
    {
        if let Some((center, _)) = model_focus(world, model.id.as_deref()) {
            return Some(center);
        }
        let effective = model.effective_transform();
        return Some(Point3::new(
            effective.position[0],
            effective.position[1],
            effective.position[2],
        ));
    }
    if let Some(light) = document
        .scene()
        .lights
        .iter()
        .find(|light| light.id.as_deref() == Some(id))
    {
        return Some(Point3::new(
            light.position[0],
            light.position[1],
            light.position[2],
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
    let id = shell.selection().primary()?.to_string();
    object_position(world, document, &id)
}

fn selection_outline_segments(
    world: &World,
    viewport: &UiRect,
    view_projection: &Matrix4<f32>,
) -> Vec<[f32; 4]> {
    let Some(shell) = world.get_resource::<EditorShell>() else {
        return Vec::new();
    };
    let Some(document) = shell
        .active_document()
        .and_then(|document| document.as_any().downcast_ref::<SceneEditorDocument>())
    else {
        return Vec::new();
    };
    let selection = shell.selection();
    if selection.is_empty() || viewport.width <= 0.0 || viewport.height <= 0.0 {
        return Vec::new();
    }
    let pick_bounds = world.get_resource::<SceneModelPickBounds>();
    let camera = camera_position(world);
    let mut segments = Vec::new();
    for id in selection.ids() {
        if segments.len() >= MAX_SELECTION_OUTLINE_SEGMENTS {
            break;
        }
        if let Some(model_bounds) = pick_bounds
            .as_ref()
            .and_then(|bounds| bounds.0.iter().find(|bounds| bounds.id == *id))
        {
            for part in &model_bounds.parts {
                let transforms = resolved_part_transforms(Some(world), model_bounds, part);
                push_mesh_silhouette(
                    &mut segments,
                    &part.mesh,
                    &transforms,
                    view_projection,
                    camera,
                    MAX_SELECTION_OUTLINE_SEGMENTS,
                );
                if segments.len() >= MAX_SELECTION_OUTLINE_SEGMENTS {
                    break;
                }
            }
            continue;
        }
        if let Some(entity) = document
            .scene()
            .entities
            .iter()
            .find(|entity| entity.id.as_deref() == Some(id.as_str()))
        {
            let mesh = entity.shape.generate();
            let transform = MathTransform::new(
                Vector3::new(
                    entity.transform.position[0],
                    entity.transform.position[1],
                    entity.transform.position[2],
                ),
                transform_quaternion(entity.transform.rotation),
                Vector3::new(
                    entity.transform.scale[0],
                    entity.transform.scale[1],
                    entity.transform.scale[2],
                ),
            );
            push_mesh_silhouette(
                &mut segments,
                &mesh,
                std::slice::from_ref(&transform),
                view_projection,
                camera,
                MAX_SELECTION_OUTLINE_SEGMENTS,
            );
        } else if let Some(light) = document
            .scene()
            .lights
            .iter()
            .find(|light| light.id.as_deref() == Some(id.as_str()))
        {
            push_light_selection_ring(
                &mut segments,
                Point3::new(light.position[0], light.position[1], light.position[2]),
                view_projection,
                viewport,
            );
        }
    }
    segments
}

#[derive(Clone, Copy, Debug, Default)]
struct SelectionEdge {
    a: u32,
    b: u32,
    count: u32,
    front: bool,
    back: bool,
}

fn quantized_position(position: Vector3<f32>) -> [i64; 3] {
    let quantize = |value: f32| (f64::from(value) * 10_000.0).round() as i64;
    [
        quantize(position.x),
        quantize(position.y),
        quantize(position.z),
    ]
}

fn selection_edge_key(a: Vector3<f32>, b: Vector3<f32>) -> ([i64; 3], [i64; 3]) {
    let a = quantized_position(a);
    let b = quantized_position(b);
    if a <= b { (a, b) } else { (b, a) }
}

fn project_selection_point(
    view_projection: &Matrix4<f32>,
    point: Vector3<f32>,
) -> Option<[f32; 2]> {
    let clip = *view_projection * Vector4::new(point.x, point.y, point.z, 1.0);
    if clip.w <= 1.0e-4 || !clip.w.is_finite() {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    Some([ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5])
}

fn project_clip_point(clip: Vector4<f32>) -> Option<[f32; 2]> {
    if clip.w <= 1.0e-4 || !clip.w.is_finite() {
        return None;
    }
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    Some([ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5])
}

fn clip_normalized_segment(start: [f32; 2], end: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let mut t0 = 0.0_f32;
    let mut t1 = 1.0_f32;
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    for (p, q) in [
        (-dx, start[0]),
        (dx, 1.0 - start[0]),
        (-dy, start[1]),
        (dy, 1.0 - start[1]),
    ] {
        if p.abs() <= 1.0e-9 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            if r > t1 {
                return None;
            }
            if r > t0 {
                t0 = r;
            }
        } else {
            if r < t0 {
                return None;
            }
            if r < t1 {
                t1 = r;
            }
        }
    }
    if t1 <= t0 {
        return None;
    }
    Some((
        [start[0] + dx * t0, start[1] + dy * t0],
        [start[0] + dx * t1, start[1] + dy * t1],
    ))
}

fn clip_segment_to_near_and_viewport(
    mut start: Vector4<f32>,
    mut end: Vector4<f32>,
) -> Option<([f32; 2], [f32; 2])> {
    const NEAR_W: f32 = 1.0e-4;
    if start.w <= NEAR_W && end.w <= NEAR_W {
        return None;
    }
    if start.w <= NEAR_W {
        let t = (NEAR_W - start.w) / (end.w - start.w);
        start += (end - start) * t;
    } else if end.w <= NEAR_W {
        let t = (NEAR_W - end.w) / (start.w - end.w);
        end += (start - end) * t;
    }
    let projected_start = project_clip_point(start)?;
    let projected_end = project_clip_point(end)?;
    clip_normalized_segment(projected_start, projected_end)
}

fn push_mesh_silhouette(
    segments: &mut Vec<[f32; 4]>,
    mesh: &ignit_mesh::MeshDescriptor,
    transforms: &[MathTransform],
    view_projection: &Matrix4<f32>,
    camera: Option<Point3<f32>>,
    max_segments: usize,
) {
    if mesh.indices.len() < 3 || transforms.is_empty() {
        return;
    }
    for transform in transforms {
        if segments.len() >= max_segments {
            break;
        }
        let matrix = transform.to_matrix();
        let world_vertices: Vec<Vector3<f32>> = mesh
            .vertices
            .iter()
            .map(|vertex| {
                let transformed = matrix
                    * Vector4::new(vertex.position.x, vertex.position.y, vertex.position.z, 1.0);
                Vector3::new(transformed.x, transformed.y, transformed.z)
            })
            .collect();
        let clip_positions: Vec<Vector4<f32>> = world_vertices
            .iter()
            .map(|point| *view_projection * Vector4::new(point.x, point.y, point.z, 1.0))
            .collect();
        let projected: Vec<Option<[f32; 2]>> = clip_positions
            .iter()
            .map(|clip| project_clip_point(*clip))
            .collect();
        let mut edges: BTreeMap<([i64; 3], [i64; 3]), SelectionEdge> = BTreeMap::new();
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = *triangle;
            let (Some(p0), Some(p1), Some(p2)) = (
                world_vertices.get(a as usize).copied(),
                world_vertices.get(b as usize).copied(),
                world_vertices.get(c as usize).copied(),
            ) else {
                continue;
            };
            let front = if let Some(camera) = camera {
                let normal = (p1 - p0).cross(p2 - p0);
                if normal.magnitude2() <= 1.0e-18 {
                    continue;
                }
                let to_camera = Vector3::new(camera.x - p0.x, camera.y - p0.y, camera.z - p0.z);
                normal.dot(to_camera) >= 0.0
            } else {
                let (Some(pa), Some(pb), Some(pc)) = (
                    projected.get(a as usize).copied().flatten(),
                    projected.get(b as usize).copied().flatten(),
                    projected.get(c as usize).copied().flatten(),
                ) else {
                    continue;
                };
                let area = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]);
                if area.abs() <= 1.0e-12 {
                    continue;
                }
                area > 0.0
            };
            for (first, second) in [(a, b), (b, c), (c, a)] {
                let Some(first_vertex) = mesh.vertices.get(first as usize) else {
                    continue;
                };
                let Some(second_vertex) = mesh.vertices.get(second as usize) else {
                    continue;
                };
                let key = selection_edge_key(first_vertex.position, second_vertex.position);
                let edge = edges.entry(key).or_insert(SelectionEdge {
                    a: first,
                    b: second,
                    ..Default::default()
                });
                edge.count += 1;
                edge.front |= front;
                edge.back |= !front;
            }
        }
        for edge in edges.values() {
            if segments.len() >= max_segments {
                break;
            }
            if edge.count != 1 && !(edge.front && edge.back) {
                continue;
            }
            let (Some(start_clip), Some(end_clip)) = (
                clip_positions.get(edge.a as usize).copied(),
                clip_positions.get(edge.b as usize).copied(),
            ) else {
                continue;
            };
            let Some((start, end)) = clip_segment_to_near_and_viewport(start_clip, end_clip) else {
                continue;
            };
            if (start[0] - end[0]).abs() <= 1.0e-6 && (start[1] - end[1]).abs() <= 1.0e-6 {
                continue;
            }
            segments.push([start[0], start[1], end[0], end[1]]);
        }
    }
}

fn push_light_selection_ring(
    segments: &mut Vec<[f32; 4]>,
    position: Point3<f32>,
    view_projection: &Matrix4<f32>,
    viewport: &UiRect,
) {
    let Some(center) = project_selection_point(
        view_projection,
        Vector3::new(position.x, position.y, position.z),
    ) else {
        return;
    };
    let radius_x = SELECTION_LIGHT_RING_PX / viewport.width.max(1.0);
    let radius_y = SELECTION_LIGHT_RING_PX / viewport.height.max(1.0);
    let step = std::f32::consts::TAU / SELECTION_LIGHT_RING_SEGMENTS as f32;
    for index in 0..SELECTION_LIGHT_RING_SEGMENTS {
        if segments.len() >= MAX_SELECTION_OUTLINE_SEGMENTS {
            break;
        }
        let a = index as f32 * step;
        let b = (index + 1) as f32 * step;
        segments.push([
            center[0] + a.cos() * radius_x,
            center[1] + a.sin() * radius_y,
            center[0] + b.cos() * radius_x,
            center[1] + b.sin() * radius_y,
        ]);
    }
}

/// Bright orange-yellow selection accent that stays readable over both dark
/// and bright scene geometry.
const SELECTION_OUTLINE_COLOR: [f32; 3] = [1.0, 0.56, 0.03];

fn selection_outline_color(_world: &World) -> [f32; 3] {
    SELECTION_OUTLINE_COLOR
}

fn publish_selection_outline(world: &mut World, segments: Vec<[f32; 4]>) {
    let outline = SceneSelectionOutline {
        segments,
        color: selection_outline_color(world),
    };
    if let Some(mut resource) = world.get_resource_mut::<SceneSelectionOutline>() {
        *resource = outline;
    } else {
        world.insert_resource(outline);
    }
}

fn clear_selection_outline(world: &mut World) {
    if let Some(mut resource) = world.get_resource_mut::<SceneSelectionOutline>() {
        resource.segments.clear();
    }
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
        let transforms = resolved_part_transforms(Some(world), model, part);
        for transform in &transforms {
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

fn audio_bus(bus: &SceneAudioBus) -> AudioBusId {
    match bus {
        SceneAudioBus::Master => AudioBusId::Master,
        SceneAudioBus::Music => AudioBusId::Music,
        SceneAudioBus::Sfx => AudioBusId::Sfx,
        SceneAudioBus::Ui => AudioBusId::Ui,
        SceneAudioBus::Ambient => AudioBusId::Ambient,
        SceneAudioBus::Voice => AudioBusId::Voice,
        SceneAudioBus::Custom(name) => AudioBusId::custom(name.clone()),
    }
}

fn audio_source_component(source: &SceneAudioSource) -> AudioSourceComponent {
    let hrtf = HrtfSettings {
        enabled: source.hrtf.enabled,
        profile: source.hrtf.profile.clone(),
        quality: match source.hrtf.quality {
            SceneAudioHrtfQuality::Low => HrtfQuality::Low,
            SceneAudioHrtfQuality::Medium => HrtfQuality::Medium,
            SceneAudioHrtfQuality::High => HrtfQuality::High,
        },
    };
    let settings = PlaybackSettings {
        volume: source.volume,
        playback_rate: source.playback_rate,
        looping: source.looping,
        spatial: source.spatial,
        attenuation: match source.attenuation {
            SceneAudioAttenuation::Linear => Attenuation::Linear,
            SceneAudioAttenuation::EaseIn => Attenuation::EaseIn,
            SceneAudioAttenuation::EaseOut => Attenuation::EaseOut,
            SceneAudioAttenuation::None => Attenuation::None,
        },
        min_distance: source.min_distance,
        max_distance: source.max_distance,
        lowpass: source.lowpass,
        spatialization_strength: source.spatialization_strength,
        doppler: source.doppler,
        doppler_strength: source.doppler_strength,
        speed_of_sound: source.speed_of_sound,
        max_doppler_ratio: source.max_doppler_ratio,
        hrtf,
        occlusion: source.occlusion,
        occlusion_lowpass: source.occlusion_lowpass,
        occlusion_gain: source.occlusion_gain,
    };
    AudioSourceComponent {
        clip: AudioClipHandle::new(source.clip.clone()),
        bus: audio_bus(&source.bus),
        settings,
        autoplay: source.autoplay,
    }
}

fn audio_zone_component(zone: &SceneAudioZone) -> AudioZone {
    AudioZone {
        shape: match &zone.shape {
            SceneAudioZoneShape::Sphere { radius } => AudioZoneShape::Sphere { radius: *radius },
            SceneAudioZoneShape::Box { half_extents } => AudioZoneShape::Box {
                half_extents: Vector3::new(half_extents[0], half_extents[1], half_extents[2]),
            },
        },
        priority: zone.priority,
        acoustics: match zone.acoustics {
            SceneAudioAcoustics::Outdoor => AudioZoneAcoustics::Outdoor,
            SceneAudioAcoustics::SmallRoom => AudioZoneAcoustics::SmallRoom,
            SceneAudioAcoustics::Hall => AudioZoneAcoustics::Hall,
            SceneAudioAcoustics::Cave => AudioZoneAcoustics::Cave,
            SceneAudioAcoustics::Muffled => AudioZoneAcoustics::Muffled,
        },
        isolation: zone.isolation,
        audible_outside: zone.audible_outside,
        enabled: zone.enabled,
    }
}

fn audio_zone_trigger_component(
    trigger: &ignit_procgeo::scene::SceneAudioTrigger,
) -> AudioZoneTrigger {
    AudioZoneTrigger {
        clip: AudioClipHandle::new(trigger.clip.clone()),
        bus: audio_bus(&trigger.bus),
        mode: match trigger.mode {
            SceneAudioTriggerMode::Once => AudioZoneTriggerMode::Once,
            SceneAudioTriggerMode::EveryEnter => AudioZoneTriggerMode::EveryEnter,
            SceneAudioTriggerMode::LoopWhileInside => AudioZoneTriggerMode::LoopWhileInside,
        },
        volume: trigger.volume,
        cooldown: trigger.cooldown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_editor::Selection;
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

    #[test]
    fn source_markers_remain_without_a_selection() {
        use ignit_light::LightType;
        use ignit_ui::{UiBuilder, UiDocumentNode};

        let mut world = viewport_world();
        ignit_ui::init(&mut world);
        let root = UiDocumentNode::new("root")
            .layout(UiLayout::row().width_full().height_full())
            .child(UiDocumentNode::new("marker").layout(UiLayout::default().size(18.0, 18.0)));
        UiBuilder::new().root(root).build(&mut world).unwrap();
        world.spawn_bundle((
            Position::new(1.0, 2.0, 3.0),
            LightDescriptor {
                light_type: LightType::Point { intensity: 1.0 },
                color: Vector3::new(1.0, 1.0, 1.0),
                direction: Vector3::new(0.0, -1.0, 0.0),
                range: 10.0,
            },
        ));

        let viewport = SceneViewport::default();
        viewport.update_marker(&mut world, "marker");
        let markers = world
            .get_resource::<crate::markers::SceneSourceOverlay>()
            .expect("source marker overlay");
        assert!(
            markers
                .markers
                .iter()
                .any(|marker| marker.kind == crate::markers::SceneMarkerKind::LightPoint),
            "ECS light markers must draw without a selection"
        );
        assert!(
            markers.lines.is_empty(),
            "non-sensor colliders must not publish outline lines"
        );
    }

    #[test]
    fn selection_outline_covers_single_multiple_and_light_selections() {
        let mut scene = test_scene("a");
        scene.lights[0].position = [0.0, 0.5, 0.0];
        add_box_entity(&mut scene, "b", [0.4, 0.0, 0.0]);
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        let mut world = World::new();
        world.insert_resource(shell);
        let viewport = UiRect::new(0.0, 0.0, 800.0, 600.0);
        let identity = Matrix4::identity();

        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select(Selection::single("a"));
        }
        let segments = selection_outline_segments(&world, &viewport, &identity);
        assert!(!segments.is_empty());
        assert!(segments.iter().flatten().all(|value| value.is_finite()));
        assert!(segments.iter().all(|segment| {
            let dx = segment[2] - segment[0];
            let dy = segment[3] - segment[1];
            dx * dx + dy * dy > 1.0e-10
        }));
        let baseline = segments;

        // Camera motion translates every projected silhouette edge.
        let moved_camera = selection_outline_segments(
            &world,
            &viewport,
            &Matrix4::from_translation(Vector3::new(-0.25, 0.0, 0.0)),
        );
        assert_eq!(moved_camera.len(), baseline.len());
        for (original, moved) in baseline.iter().zip(&moved_camera) {
            assert!((moved[0] - (original[0] - 0.125)).abs() < 1.0e-4);
            assert!((moved[1] - original[1]).abs() < 1.0e-4);
            assert!((moved[2] - (original[2] - 0.125)).abs() < 1.0e-4);
            assert!((moved[3] - original[3]).abs() < 1.0e-4);
        }

        // Moving the selected object moves its projected silhouette.
        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            let document = shell
                .active_document_mut()
                .unwrap()
                .as_any_mut()
                .downcast_mut::<SceneEditorDocument>()
                .unwrap();
            document.scene_mut().entities[0].transform.position[0] = 0.25;
        }
        let moved = selection_outline_segments(&world, &viewport, &identity);
        assert_eq!(moved.len(), baseline.len());
        for (original, moved) in baseline.iter().zip(&moved) {
            assert!((moved[0] - (original[0] + 0.125)).abs() < 1.0e-4);
            assert!((moved[2] - (original[2] + 0.125)).abs() < 1.0e-4);
        }

        // Multi-selection outlines every selected mesh plus a ring for lights.
        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select(Selection::multiple(["a", "b", "light"]));
        }
        let multiple = selection_outline_segments(&world, &viewport, &identity);
        assert!(
            multiple.len() >= baseline.len() * 2 + SELECTION_LIGHT_RING_SEGMENTS,
            "silhouette edges plus light ring should be published"
        );

        // Unknown ids and empty selections publish nothing.
        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select(Selection::single("missing"));
        }
        assert!(selection_outline_segments(&world, &viewport, &identity).is_empty());
        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select(Selection::none());
        }
        assert!(selection_outline_segments(&world, &viewport, &identity).is_empty());
    }

    #[test]
    fn selection_outline_traces_the_mesh_silhouette_instead_of_a_bounding_box() {
        let mut scene = SceneBuilder::new();
        scene.entities.push(EntityDescriptor {
            physics: None,
            id: Some("sphere".into()),
            label: None,
            shape: SceneShape::UvSphere {
                radius: 0.5,
                segments: 16,
                rings: 8,
            },
            material: "m".into(),
            transform: TransformDef::default(),
            material_override: None,
        });
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(Selection::single("sphere"));
        let mut world = World::new();
        world.insert_resource(shell);
        let segments = selection_outline_segments(
            &world,
            &UiRect::new(0.0, 0.0, 800.0, 600.0),
            &Matrix4::identity(),
        );
        assert!(
            segments.len() > 12,
            "sphere silhouette should trace curved mesh edges, got {}",
            segments.len()
        );
        let min_x = segments
            .iter()
            .flat_map(|segment| [segment[0], segment[2]])
            .fold(f32::INFINITY, f32::min);
        let max_x = segments
            .iter()
            .flat_map(|segment| [segment[0], segment[2]])
            .fold(f32::NEG_INFINITY, f32::max);
        let min_y = segments
            .iter()
            .flat_map(|segment| [segment[1], segment[3]])
            .fold(f32::INFINITY, f32::min);
        let max_y = segments
            .iter()
            .flat_map(|segment| [segment[1], segment[3]])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(max_x - min_x > 0.1 && max_y - min_y > 0.1);
        // A bounding box has vertices at its corners; a sphere silhouette has
        // points on its curved perimeter instead.
        let has_corner = segments.iter().any(|segment| {
            [0, 2].iter().any(|x_index| {
                [1, 3].iter().any(|y_index| {
                    let x = segment[*x_index];
                    let y = segment[*y_index];
                    ((x - min_x).abs() < 1.0e-4 || (x - max_x).abs() < 1.0e-4)
                        && ((y - min_y).abs() < 1.0e-4 || (y - max_y).abs() < 1.0e-4)
                })
            })
        });
        assert!(
            !has_corner,
            "silhouette edges should not collapse to bounding-box corners"
        );
    }

    #[test]
    fn selection_outline_uses_imported_model_meshes() {
        let mut scene = test_scene("a");
        scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some("fox".into()),
            label: Some("Fox".into()),
            path: "Models/Fox.glb".into(),
            transform: TransformDef::default(),
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(Selection::single("fox"));
        let mut world = World::new();
        world.insert_resource(shell);
        world.insert_resource(SceneModelPickBounds(vec![ModelPickBounds {
            id: "fox".into(),
            entity: None,
            parts: vec![ModelPartPickBounds {
                mesh: Arc::new(ignit_procgeo::shapes::box_(Vector3::new(2.0, 2.0, 2.0))),
                local_min: Vector3::new(-1.0, -1.0, -1.0),
                local_max: Vector3::new(1.0, 1.0, 1.0),
                transforms: vec![MathTransform::new(
                    Vector3::new(0.0, 0.0, 0.0),
                    Quaternion::new(1.0, 0.0, 0.0, 0.0),
                    Vector3::new(0.25, 0.25, 0.25),
                )],
            }],
        }]));
        let segments = selection_outline_segments(
            &world,
            &UiRect::new(0.0, 0.0, 800.0, 600.0),
            &Matrix4::identity(),
        );
        assert!(!segments.is_empty());
        // Local ±1 at 0.25 scale projects to ±0.25 NDC → normalized 0.375..0.625.
        for value in segments.iter().flatten() {
            assert!(
                *value >= 0.374 && *value <= 0.626,
                "unexpected outline coordinate {value}"
            );
        }
        let min_x = segments
            .iter()
            .flat_map(|segment| [segment[0], segment[2]])
            .fold(f32::INFINITY, f32::min);
        let max_x = segments
            .iter()
            .flat_map(|segment| [segment[0], segment[2]])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((min_x - 0.375).abs() < 1.0e-3);
        assert!((max_x - 0.625).abs() < 1.0e-3);
    }

    #[test]
    fn selection_outline_is_cleared_by_hiding_and_missing_camera() {
        let mut world = viewport_world();
        let mut scene = test_scene("a");
        add_box_entity(&mut scene, "b", [1.0, 0.0, 0.0]);
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(Selection::multiple(["a", "b"]));
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        publish_selection_outline(&mut world, vec![[0.1, 0.2, 0.3, 0.4], [0.5, 0.6, 0.7, 0.8]]);
        assert_eq!(
            world
                .get_resource::<SceneSelectionOutline>()
                .unwrap()
                .segments
                .len(),
            2
        );

        // Cleared when the editor viewport hides or switches away from a scene.
        viewport.hide_content(&mut world);
        assert!(
            world
                .get_resource::<SceneSelectionOutline>()
                .unwrap()
                .segments
                .is_empty()
        );

        // Refreshing without an active camera clears stale silhouette edges too.
        publish_selection_outline(&mut world, vec![[0.1, 0.2, 0.3, 0.4]]);
        viewport.update_marker(&mut world, "missing-marker");
        assert!(
            world
                .get_resource::<SceneSelectionOutline>()
                .unwrap()
                .segments
                .is_empty()
        );
    }

    #[test]
    fn selection_outline_limits_the_number_of_published_segments() {
        let mut scene = SceneBuilder::new();
        let mut ids = Vec::new();
        for index in 0..(MAX_SELECTION_OUTLINE_SEGMENTS / 2 + 12) {
            let id = format!("e{index}");
            scene.entities.push(EntityDescriptor {
                physics: None,
                id: Some(id.clone()),
                label: None,
                shape: SceneShape::Box {
                    size: [0.5, 0.5, 0.5],
                },
                material: "m".into(),
                transform: TransformDef::default(),
                material_override: None,
            });
            ids.push(id);
        }
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(Selection::multiple(ids));
        let mut world = World::new();
        world.insert_resource(shell);
        let segments = selection_outline_segments(
            &world,
            &UiRect::new(0.0, 0.0, 800.0, 600.0),
            &Matrix4::identity(),
        );
        assert_eq!(segments.len(), MAX_SELECTION_OUTLINE_SEGMENTS);
    }

    #[test]
    fn selection_outline_segments_clip_against_near_plane_and_viewport() {
        let identity = Matrix4::identity();
        // One endpoint behind the camera: the edge must be clipped to the near
        // plane rather than discarded outright.
        let clipped = clip_segment_to_near_and_viewport(
            Vector4::new(-2.0, 0.0, -1.0, -1.0),
            Vector4::new(0.0, 0.0, 0.1, 1.0),
        )
        .expect("near-plane crossing edge stays visible");
        assert!(clipped.0[0] >= 0.0 && clipped.0[0] <= 1.0);
        assert!(clipped.0[1] >= 0.0 && clipped.0[1] <= 1.0);
        assert!(clipped.1[0] >= 0.0 && clipped.1[0] <= 1.0);
        assert!((clipped.1[0] - 0.5).abs() < 1.0e-4);
        // Edges extending far offscreen are clipped to the viewport bounds.
        let offscreen = clip_segment_to_near_and_viewport(
            identity * Vector4::new(-4.0, 0.0, 0.0, 1.0),
            identity * Vector4::new(4.0, 0.0, 0.0, 1.0),
        )
        .expect("offscreen edge crosses the viewport");
        assert!(offscreen.0[0] >= 0.0 && offscreen.1[0] <= 1.0);
        assert!((offscreen.0[1] - 0.5).abs() < 1.0e-4);
        assert!(
            clip_segment_to_near_and_viewport(
                identity * Vector4::new(-4.0, 2.0, 0.0, 1.0),
                identity * Vector4::new(4.0, 2.0, 0.0, 1.0),
            )
            .is_none()
        );
    }

    #[test]
    fn placement_target_at_falls_back_without_a_camera() {
        let world = World::new();
        let viewport = SceneViewport::new();
        let target = viewport.placement_target_at(
            &world,
            &UiRect::new(0.0, 0.0, 800.0, 600.0),
            UiPoint::new(400.0, 300.0),
        );
        assert!((target - viewport.placement_target()).magnitude() < 1.0e-5);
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
    fn shift_and_middle_drags_pan_the_orbit_camera() {
        let mut world = viewport_world();
        let mut viewport = SceneViewport::default();
        let start = viewport.orbit.target;

        let mut press = viewport_input(UiPoint::new(400.0, 300.0));
        press.primary_pressed = true;
        press.primary_down = true;
        press.modifiers.shift = true;
        viewport.handle_input(&mut world, &press);
        let mut drag = viewport_input(UiPoint::new(460.0, 330.0));
        drag.primary_down = true;
        drag.modifiers.shift = true;
        viewport.handle_input(&mut world, &drag);
        assert!(
            (viewport.orbit.target - start).magnitude() > 1.0e-4,
            "Shift+left-drag must pan the orbit camera"
        );
        let after_shift = viewport.orbit.target;
        let mut release = viewport_input(UiPoint::new(460.0, 330.0));
        release.primary_released = true;
        viewport.handle_input(&mut world, &release);

        let mut press = viewport_input(UiPoint::new(400.0, 300.0));
        press.middle_pressed = true;
        press.middle_down = true;
        viewport.handle_input(&mut world, &press);
        let mut drag = viewport_input(UiPoint::new(460.0, 330.0));
        drag.middle_down = true;
        viewport.handle_input(&mut world, &drag);
        assert!(
            (viewport.orbit.target - after_shift).magnitude() > 1.0e-4,
            "middle-button drag must pan the orbit camera"
        );
    }

    #[test]
    fn alt_left_drag_orbits_the_camera() {
        let mut world = viewport_world();
        let mut viewport = SceneViewport::default();
        let start_yaw = viewport.orbit.yaw;

        let mut press = viewport_input(UiPoint::new(400.0, 300.0));
        press.primary_pressed = true;
        press.primary_down = true;
        press.modifiers.alt = true;
        viewport.handle_input(&mut world, &press);
        let mut drag = viewport_input(UiPoint::new(450.0, 300.0));
        drag.primary_down = true;
        drag.modifiers.alt = true;
        viewport.handle_input(&mut world, &drag);
        assert!((viewport.orbit.yaw - start_yaw).abs() > 1.0e-3);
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
            material_override: None,
        });
        scene.lights.push(ignit_procgeo::scene::SceneLight {
            id: Some("light".to_string()),
            ..Default::default()
        });
        scene
    }

    #[test]
    fn object_component_names_report_preview_components() {
        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let scene = test_scene("a");
        viewport.sync(&mut world, &scene, 1);

        let entity_components = viewport.object_component_names(&world, "a");
        assert!(entity_components.contains(&"ModelDescriptor".to_string()));
        assert!(entity_components.contains(&"ModelInstances".to_string()));
        let light_components = viewport.object_component_names(&world, "light");
        assert!(light_components.contains(&"LightDescriptor".to_string()));
        assert!(light_components.contains(&"Position".to_string()));
        assert!(
            viewport
                .object_component_names(&world, "missing")
                .is_empty()
        );
    }

    #[test]
    fn audio_sources_and_zones_spawn_live_preview_entities_and_markers() {
        use crate::markers::{SceneMarkerKind, compute_source_overlay};

        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let mut scene = test_scene("a");
        scene.add_audio_source(SceneAudioSource {
            id: Some("ambience".into()),
            label: Some("Room ambience".into()),
            clip: "Audio/room_ambience.wav".into(),
            position: [30.0, 2.0, 0.0],
            bus: SceneAudioBus::Ambient,
            volume: 0.5,
            looping: true,
            min_distance: 1.5,
            max_distance: 16.0,
            hrtf: ignit_procgeo::scene::SceneAudioHrtf {
                enabled: true,
                profile: None,
                quality: SceneAudioHrtfQuality::High,
            },
            ..Default::default()
        });
        scene.add_audio_zone(SceneAudioZone {
            id: Some("room".into()),
            label: Some("Audio room".into()),
            shape: SceneAudioZoneShape::Box {
                half_extents: [5.0, 5.0, 5.0],
            },
            position: [30.0, 5.0, 0.0],
            priority: 3,
            acoustics: SceneAudioAcoustics::Cave,
            isolation: 0.55,
            audible_outside: false,
            trigger: Some(ignit_procgeo::scene::SceneAudioTrigger {
                clip: "Audio/room_enter.wav".into(),
                bus: SceneAudioBus::Custom("radio".into()),
                mode: SceneAudioTriggerMode::EveryEnter,
                volume: 0.85,
                cooldown: 0.5,
            }),
            ..Default::default()
        });
        viewport.sync(&mut world, &scene, 1);

        let source_components = viewport.object_component_names(&world, "ambience");
        assert!(source_components.contains(&"AudioSource".to_string()));
        assert!(source_components.contains(&"Position".to_string()));
        let zone_components = viewport.object_component_names(&world, "room");
        assert!(zone_components.contains(&"AudioZone".to_string()));
        assert!(zone_components.contains(&"AudioZoneTrigger".to_string()));
        assert!(zone_components.contains(&"Position".to_string()));
        assert!(zone_components.contains(&"Rotation".to_string()));

        let (_, source_entity) = viewport.preview.audio_sources[0].clone();
        let source = world
            .get_component_store::<AudioSourceComponent>()
            .and_then(|store| store.get_component(source_entity.index).cloned())
            .expect("preview AudioSource component");
        assert_eq!(source.clip, AudioClipHandle::new("Audio/room_ambience.wav"));
        assert_eq!(source.bus, AudioBusId::Ambient);
        assert_eq!(source.settings.volume, 0.5);
        assert!(source.settings.looping);
        assert_eq!(source.settings.min_distance, 1.5);
        assert_eq!(source.settings.max_distance, 16.0);
        assert!(source.settings.hrtf.enabled);
        assert_eq!(source.settings.hrtf.quality, HrtfQuality::High);

        let (_, zone_entity) = viewport.preview.audio_zones[0].clone();
        let zone = world
            .get_component_store::<AudioZone>()
            .and_then(|store| store.get_component(zone_entity.index).cloned())
            .expect("preview AudioZone component");
        assert_eq!(
            zone.shape,
            AudioZoneShape::Box {
                half_extents: Vector3::new(5.0, 5.0, 5.0)
            }
        );
        assert_eq!(zone.priority, 3);
        assert_eq!(zone.acoustics, AudioZoneAcoustics::Cave);
        assert_eq!(zone.isolation, 0.55);
        assert!(!zone.audible_outside);
        let trigger = world
            .get_component_store::<AudioZoneTrigger>()
            .and_then(|store| store.get_component(zone_entity.index).cloned())
            .expect("preview AudioZoneTrigger component");
        assert_eq!(trigger.clip, AudioClipHandle::new("Audio/room_enter.wav"));
        assert_eq!(trigger.bus, AudioBusId::custom("radio"));
        assert_eq!(trigger.mode, AudioZoneTriggerMode::EveryEnter);
        assert_eq!(trigger.volume, 0.85);
        assert_eq!(trigger.cooldown, 0.5);

        let overlay = compute_source_overlay(&world);
        assert!(
            overlay
                .markers
                .iter()
                .any(|marker| marker.kind == SceneMarkerKind::AudioSource
                    && (marker.position[0] - 30.0).abs() < 1.0e-5),
            "spawned audio sources must publish speaker markers"
        );
        assert!(
            !overlay.lines.is_empty(),
            "triggered audio zones must publish outline lines"
        );

        viewport.hide_content(&mut world);
        assert!(viewport.preview.audio_sources.is_empty());
        assert!(viewport.preview.audio_zones.is_empty());
        assert!(
            world
                .get_component_store::<AudioSourceComponent>()
                .is_none_or(|store| store.get_component(source_entity.index).is_none())
        );
        assert!(
            world
                .get_component_store::<AudioZone>()
                .is_none_or(|store| store.get_component(zone_entity.index).is_none())
        );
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
            material_override: None,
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
    fn sync_updates_shape_edits_in_place_without_orphaning_preview_entities() {
        let mut world = World::new();
        let mut viewport = SceneViewport::default();
        let scene = test_scene("a");
        viewport.sync(&mut world, &scene, 1);
        let before_entity = viewport.preview.models[0].entity;
        let before_mesh = world
            .get_component_store::<ModelDescriptor>()
            .and_then(|store| store.get_component(before_entity.index).cloned())
            .expect("preview model")
            .mesh;
        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .dense
                .len(),
            1
        );

        let mut resized = scene.clone();
        resized.entities[0].shape = SceneShape::UvSphere {
            radius: 0.75,
            segments: 24,
            rings: 12,
        };
        viewport.sync(&mut world, &resized, 2);
        assert_eq!(viewport.preview.models.len(), 1);
        assert_eq!(viewport.preview.models[0].entity, before_entity);
        let descriptor_count = world
            .get_component_store::<ModelDescriptor>()
            .unwrap()
            .dense
            .len();
        assert_eq!(
            descriptor_count, 1,
            "shape edits must not leave the old preview entity behind"
        );
        let after_mesh = world
            .get_component_store::<ModelDescriptor>()
            .and_then(|store| store.get_component(before_entity.index).cloned())
            .expect("reused preview model")
            .mesh;
        assert!(
            !std::sync::Arc::ptr_eq(&before_mesh, &after_mesh),
            "the reused entity carries the newly generated mesh"
        );
        assert_ne!(before_mesh.vertices.len(), after_mesh.vertices.len());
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
    fn grouped_scene_objects_are_pickable_and_adopt_hierarchy_hosts() {
        let mut world = World::new();
        let mut scene = test_scene("child");
        scene.add_group(ignit_procgeo::scene::SceneGroup {
            id: Some("group".into()),
            label: Some("Group".into()),
            transform: TransformDef {
                position: [5.0, 0.0, 0.0],
                ..Default::default()
            },
        });
        scene.set_parent("child", Some("group")).unwrap();

        let built = scene.build();
        let (mesh, material, _) = built.into_iter().next().expect("child mesh");
        let group = world.spawn_bundle((LocalTransform(MathTransform::from(TransformDef {
            position: [5.0, 0.0, 0.0],
            ..Default::default()
        })),));
        let existing = world.spawn_entity();
        world
            .attach_component(
                &existing,
                ModelDescriptor {
                    label: "child".into(),
                    mesh: std::sync::Arc::new(mesh),
                    materials: vec![material],
                },
            )
            .unwrap();
        let mut instances = ModelInstances::new();
        instances.add_instance(MathTransform::identity());
        world.attach_component(&existing, instances).unwrap();
        world
            .attach_component(&existing, LocalTransform(MathTransform::identity()))
            .unwrap();
        ignit_ecs::hierarchy::add_child(&mut world, &group, &existing).unwrap();
        ignit_ecs_bridge::propagate_transforms(&mut world);

        let mut viewport = SceneViewport::default();
        viewport.sync(&mut world, &scene, 1);
        assert_eq!(viewport.preview.models.len(), 1);
        assert_eq!(viewport.preview.models[0].entity, existing);
        assert!(!viewport.preview.models[0].owned);
        assert_eq!(
            world
                .get_component_store::<ModelDescriptor>()
                .unwrap()
                .dense
                .len(),
            1,
            "grouped host entity is adopted instead of cloned"
        );
        let picked_x = {
            let bounds = world
                .get_resource::<SceneModelPickBounds>()
                .expect("pick bounds");
            let target = bounds
                .0
                .iter()
                .find(|target| target.id == "child")
                .expect("grouped child is pickable");
            target.parts[0].transforms[0].position.x
        };
        assert!((picked_x - 5.0).abs() < 1e-4);

        let mut moved = scene.clone();
        moved.entities[0].transform.position[0] = 2.0;
        viewport.sync(&mut world, &moved, 2);
        let local = world
            .get_component_store::<LocalTransform>()
            .unwrap()
            .get_component(existing.index)
            .copied()
            .expect("local transform");
        assert!((local.0.position.x - 2.0).abs() < 1e-4);
        let instance = world
            .get_component_store::<ModelInstances>()
            .unwrap()
            .get_component(existing.index)
            .and_then(|instances| instances.0.values().next())
            .copied()
            .expect("identity instance");
        assert!(
            (instance.position.x).abs() < 1e-4,
            "hierarchy host must not receive the world pose a second time"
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
            constraint: DragConstraint::Free,
            modal: false,
            numeric: String::new(),
            start_pointer: UiPoint::new(0.0, 0.0),
            screen_origin: None,
            camera_right: Vector3::unit_x(),
            camera_up: Vector3::unit_y(),
            camera_forward: Vector3::unit_z(),
            axes: [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()],
            world_per_pixel: 0.01,
            reference_position: Point3::new(0.0, 0.0, 0.0),
            plane_anchor: Point3::new(0.0, 0.0, 0.0),
            plane_start_hit: Point3::new(0.0, 0.0, 0.0),
            base_position: Point3::new(0.0, 0.0, 0.0),
            base_rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
            base_scale: Vector3::new(1.0, 1.0, 1.0),
            targets: vec![DragTarget {
                id: "a".into(),
                position: Vector3::new(0.0, 0.0, 0.0),
                rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
                scale: Vector3::new(1.0, 1.0, 1.0),
            }],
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
            2.0,
            DragConstraint::Free,
            [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()],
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
    fn modal_g_r_s_numeric_transforms_apply_and_commit_undo_steps() {
        let mut world = viewport_world();
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(test_scene("a"))),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let pointer = UiPoint::new(400.0, 300.0);

        let mut input = viewport_input(pointer);
        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        assert!(viewport.is_transforming());
        assert_eq!(viewport.hud(), Some(("G", HudTone::Incomplete)));
        input.keys_pressed = vec![
            UiKey::Character('x'),
            UiKey::Character('2'),
            UiKey::Character('.'),
            UiKey::Character('5'),
            UiKey::Enter,
        ];
        viewport.handle_input(&mut world, &input);
        assert!(!viewport.is_transforming());
        assert_eq!(viewport.hud(), Some(("GX2.5", HudTone::Committed)));
        let position = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.position
        };
        assert!((position[0] - 2.5).abs() < 1.0e-5);
        assert_eq!(position[1], 0.0);

        input.keys_pressed = vec![UiKey::Character('r')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![
            UiKey::Character('y'),
            UiKey::Character('9'),
            UiKey::Character('0'),
            UiKey::Enter,
        ];
        viewport.handle_input(&mut world, &input);
        let rotation = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.rotation
        };
        assert!((rotation[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        assert!((rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);

        input.keys_pressed = vec![UiKey::Character('s')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('2'), UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let scale = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.scale
        };
        assert_eq!(scale, [2.0, 2.0, 2.0]);

        let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Scale object"));
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Rotate object"));
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Move object"));
    }

    #[test]
    fn confirming_a_modal_transform_without_movement_leaves_no_undo_entry() {
        let mut world = viewport_world();
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(test_scene("a"))),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let mut input = viewport_input(UiPoint::new(400.0, 300.0));

        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        assert_eq!(viewport.hud(), None);

        let shell = world.get_resource::<EditorShell>().unwrap();
        assert!(!shell.can_undo());
        assert!(!shell.active_document().unwrap().is_dirty());
    }

    #[test]
    fn escape_cancels_a_modal_transform_and_restores_the_document() {
        let mut world = viewport_world();
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(test_scene("a"))),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let pointer = UiPoint::new(400.0, 300.0);

        let mut input = viewport_input(pointer);
        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('x'), UiKey::Character('4'), UiKey::Enter];
        // Confirm first so there is an edit to protect, then move again and
        // cancel with Escape after a live edit has started.
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('x')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('7')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Escape];
        viewport.handle_input(&mut world, &input);
        assert!(!viewport.is_transforming());
        assert!(matches!(
            viewport.hud(),
            Some((text, HudTone::Cancelled)) if text.contains("GX7 cancelled")
        ));
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<crate::document::SceneEditorDocument>()
            .unwrap();
        assert!((document.entity(0).unwrap().transform.position[0] - 4.0).abs() < 1.0e-5);
    }

    #[test]
    fn camera_orbit_does_not_reset_transformed_preview_instances() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        let scene = test_scene("a");
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene.clone())),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        viewport.sync(&mut world, &scene, 1);
        let drag = SceneDrag {
            id: "a".into(),
            mode: SceneDragMode::Move,
            constraint: DragConstraint::Axis(0),
            modal: false,
            numeric: String::new(),
            start_pointer: UiPoint::new(0.0, 0.0),
            screen_origin: None,
            camera_right: Vector3::unit_x(),
            camera_up: Vector3::unit_y(),
            camera_forward: Vector3::unit_z(),
            axes: [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()],
            world_per_pixel: 0.01,
            reference_position: Point3::new(0.0, 0.0, 0.0),
            plane_anchor: Point3::new(0.0, 0.0, 0.0),
            plane_start_hit: Point3::new(0.0, 0.0, 0.0),
            base_position: Point3::new(0.0, 0.0, 0.0),
            base_rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
            base_scale: Vector3::new(1.0, 1.0, 1.0),
            targets: vec![DragTarget {
                id: "a".into(),
                position: Vector3::new(0.0, 0.0, 0.0),
                rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
                scale: Vector3::new(1.0, 1.0, 1.0),
            }],
            moved: true,
        };
        apply_scene_drag_move(&mut world, &drag, Point3::new(3.0, 2.0, 0.0));
        commit_scene_drag(&mut world, &drag);
        let updated_scene = world
            .get_resource::<EditorShell>()
            .unwrap()
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<crate::document::SceneEditorDocument>()
            .unwrap()
            .scene()
            .clone();
        viewport.sync(&mut world, &updated_scene, 2);
        let entity = viewport.preview.models[0].entity;
        let instance_x = |world: &World| {
            world
                .get_component_store::<ModelInstances>()
                .unwrap()
                .get_component(entity.index)
                .and_then(|instances| instances.0.values().next())
                .map(|transform| transform.position.x)
                .expect("preview instance")
        };
        assert!((instance_x(&world) - 3.0).abs() < 1.0e-5);
        viewport.orbit.yaw += 0.7;
        viewport.update_camera(&mut world);
        assert!((instance_x(&world) - 3.0).abs() < 1.0e-5);
    }

    #[test]
    fn raycast_targets_respects_placement_transform_and_mesh_bounds() {
        let transform = MathTransform::new(
            Vector3::new(10.0, 2.2, 0.0),
            cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(2.0, 2.0, 2.0),
        );
        let mesh = Arc::new(SceneShape::Box { size: [1.0; 3] }.generate());
        let bounds = SceneModelPickBounds(vec![ModelPickBounds {
            id: "helmet".into(),
            entity: None,
            parts: vec![ModelPartPickBounds {
                mesh,
                local_min: Vector3::new(-0.5, -0.5, -0.5),
                local_max: Vector3::new(0.5, 0.5, 0.5),
                transforms: vec![transform],
            }],
        }]);
        let origin = Point3::new(10.0, 2.2, 10.0);
        let direction = Vector3::new(0.0, 0.0, -1.0);
        assert_eq!(
            raycast_targets(&bounds, origin, direction).as_deref(),
            Some("helmet")
        );
        let corner = Point3::new(10.9, 2.2, 10.0);
        assert_eq!(
            raycast_targets(&bounds, corner, direction).as_deref(),
            Some("helmet")
        );
        let outside = Point3::new(11.1, 2.2, 10.0);
        assert!(raycast_targets(&bounds, outside, direction).is_none());
        assert!(raycast_targets(&bounds, origin, Vector3::new(1.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn transform_quaternion_uses_document_wx_yz_order() {
        assert_eq!(
            transform_quaternion([1.0, 0.0, 0.0, 0.0]),
            Quaternion::new(1.0, 0.0, 0.0, 0.0)
        );
        let expected = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(0.5));
        let actual = transform_quaternion([expected.s, expected.v.x, expected.v.y, expected.v.z]);
        let rotated = actual * Vector3::unit_x();
        let expected_rotated = expected * Vector3::unit_x();
        assert!((rotated - expected_rotated).magnitude() < 1.0e-5);
    }

    #[test]
    fn material_override_marks_adopted_entity_dirty_without_moving() {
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
        assert_eq!(viewport.preview.models[0].entity, existing);
        let _ = world.attach_component(&existing, ModelDirty(false));

        let mut edited = scene.clone();
        edited.entities[0].material_override = Some(ignit_shader_pbr::PbrMaterialOverride {
            base_color: Some(ignit_shader_pbr::PbrColorChannelOverride {
                mode: ignit_shader_pbr::PbrChannelMode::Value,
                value: [0.0, 0.0, 1.0, 1.0],
                texture: None,
            }),
            ..Default::default()
        });
        viewport.sync(&mut world, &edited, 2);
        let dirty = world
            .get_component_store::<ModelDirty>()
            .and_then(|store| store.get_component(existing.index).copied())
            .map(|dirty| dirty.0)
            .unwrap_or(false);
        assert!(
            dirty,
            "material edit must mark adopted entity dirty immediately"
        );
        let material = world
            .get_component_store::<ModelDescriptor>()
            .and_then(|store| store.get_component(existing.index).cloned())
            .and_then(|descriptor| descriptor.materials.first().cloned())
            .expect("patched material");
        let snapshot = ignit_shader_pbr::inspect_pbr_material(material.as_ref())
            .expect("patched PBR material");
        assert!(snapshot.base_color[2] > 0.9 && snapshot.base_color[0] < 0.01);
    }

    #[test]
    fn arrow_keys_nudge_modal_move_rotate_and_scale() {
        let mut world = viewport_world();
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(test_scene("a"))),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let pointer = UiPoint::new(400.0, 300.0);
        let mut input = viewport_input(pointer);

        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('x'), UiKey::ArrowLeft];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::ArrowLeft];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let position = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.position
        };
        assert!((position[0] + 0.2).abs() < 1.0e-4);

        input.keys_pressed = vec![UiKey::Character('r')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('y'), UiKey::ArrowUp];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let rotation = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            transform_quaternion(document.entity(0).unwrap().transform.rotation)
        };
        let expected = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(1.0_f32.to_radians()));
        let actual = rotation * Vector3::unit_x();
        let expected_rotated = expected * Vector3::unit_x();
        assert!((actual - expected_rotated).magnitude() < 1.0e-4);

        input.keys_pressed = vec![UiKey::Character('s')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('z'), UiKey::ArrowRight];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let scale = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.scale
        };
        assert!((scale[2] - 1.05).abs() < 1.0e-4);
        assert!((scale[0] - 1.0).abs() < 1.0e-4);
        assert!((scale[1] - 1.0).abs() < 1.0e-4);
    }

    #[test]
    fn orientation_axes_cover_world_local_and_view() {
        let local_rotation =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2));
        let camera_rotation = Quaternion::new(1.0, 0.0, 0.0, 0.0);
        let world = orientation_axes(TransformOrientation::World, local_rotation, camera_rotation);
        assert!((world[0] - Vector3::unit_x()).magnitude() < 1.0e-5);
        assert!((world[1] - Vector3::unit_y()).magnitude() < 1.0e-5);
        assert!((world[2] - Vector3::unit_z()).magnitude() < 1.0e-5);

        let local = orientation_axes(TransformOrientation::Local, local_rotation, camera_rotation);
        assert!((local[0] - local_rotation * Vector3::unit_x()).magnitude() < 1.0e-5);
        assert!((local[1] - Vector3::unit_y()).magnitude() < 1.0e-5);
        assert!((local[2] - local_rotation * Vector3::unit_z()).magnitude() < 1.0e-5);
        assert!((local[0] - Vector3::unit_x()).magnitude() > 0.5);

        // Identity camera rotation means look along +X with +Y up and +Z
        // right; view axes are screen right, screen up, and toward the viewer.
        let view = orientation_axes(TransformOrientation::View, local_rotation, camera_rotation);
        assert!((view[0] - Vector3::unit_z()).magnitude() < 1.0e-5);
        assert!((view[1] - Vector3::unit_y()).magnitude() < 1.0e-5);
        assert!((view[2] + Vector3::unit_x()).magnitude() < 1.0e-5);
        assert!((view[0].cross(view[1]) - view[2]).magnitude() < 1.0e-5);
    }

    #[test]
    fn local_orientation_constrains_modal_moves_and_rotations_to_model_axes() {
        let mut world = viewport_world();
        let mut shell = EditorShell::new();
        let mut scene = test_scene("a");
        let local_rotation =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2));
        scene.entities[0].transform.rotation = [
            local_rotation.s,
            local_rotation.v.x,
            local_rotation.v.y,
            local_rotation.v.z,
        ];
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select_one("a");
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        viewport.orientation = TransformOrientation::Local;
        let pointer = UiPoint::new(400.0, 300.0);
        let mut input = viewport_input(pointer);

        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('x'), UiKey::Character('2'), UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let axis = local_rotation * Vector3::unit_x();
        let position = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            document.entity(0).unwrap().transform.position
        };
        assert!((position[0] - axis.x * 2.0).abs() < 1.0e-4);
        assert!((position[2] - axis.z * 2.0).abs() < 1.0e-4);

        input.keys_pressed = vec![UiKey::Character('r')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![
            UiKey::Character('z'),
            UiKey::Character('9'),
            UiKey::Character('0'),
            UiKey::Enter,
        ];
        viewport.handle_input(&mut world, &input);
        let expected = Quaternion::from_axis_angle(
            local_rotation * Vector3::unit_z(),
            Rad(std::f32::consts::FRAC_PI_2),
        ) * local_rotation;
        let actual = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            transform_quaternion(document.entity(0).unwrap().transform.rotation)
        };
        let rotated = actual * Vector3::unit_x();
        let expected_rotated = expected * Vector3::unit_x();
        assert!((rotated - expected_rotated).magnitude() < 1.0e-4);
    }

    #[test]
    fn world_axis_scaling_projects_onto_local_scale_components() {
        let rotation =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2));
        let base = Vector3::new(1.0, 1.0, 1.0);
        let scaled = scale_along_world_axis(base, rotation, Vector3::unit_x(), 2.0);
        // World +X aligns with local -Z after a +90° Y rotation.
        assert!((scaled.x - 1.0).abs() < 1.0e-5);
        assert!((scaled.y - 1.0).abs() < 1.0e-5);
        assert!((scaled.z - 2.0).abs() < 1.0e-5);

        let local = scale_along_world_axis(base, rotation, rotation * Vector3::unit_x(), 3.0);
        assert!((local.x - 3.0).abs() < 1.0e-5);
        assert!((local.y - 1.0).abs() < 1.0e-5);
        assert!((local.z - 1.0).abs() < 1.0e-5);
    }

    fn add_box_entity(scene: &mut SceneBuilder, id: &str, position: [f32; 3]) {
        scene.entities.push(EntityDescriptor {
            physics: None,
            id: Some(id.to_string()),
            label: Some(id.to_string()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "m".into(),
            transform: TransformDef {
                position,
                ..Default::default()
            },
            material_override: None,
        });
    }

    #[test]
    fn viewport_pick_selection_uses_shift_add_and_ctrl_toggle() {
        let mut world = World::new();
        let mut scene = test_scene("a");
        add_box_entity(&mut scene, "b", [1.0, 0.0, 0.0]);
        add_box_entity(&mut scene, "c", [2.0, 0.0, 0.0]);
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        world.insert_resource(shell);
        let shift = UiModifiers {
            shift: true,
            ..Default::default()
        };
        let ctrl = UiModifiers {
            ctrl: true,
            ..Default::default()
        };
        let cmd = UiModifiers {
            super_key: true,
            ..Default::default()
        };
        let selected = |world: &World| {
            let shell = world.get_resource::<EditorShell>().unwrap();
            (
                shell.selection().ids().to_vec(),
                shell.selection().primary().map(str::to_string),
            )
        };

        assert_eq!(
            select_pick(&mut world, Some("a"), UiModifiers::default()),
            ViewportPick::Entity("a".into())
        );
        assert_eq!(selected(&world), (vec!["a".to_string()], Some("a".into())));

        assert_eq!(
            select_pick(&mut world, Some("b"), shift),
            ViewportPick::Entity("b".into())
        );
        assert_eq!(
            selected(&world),
            (vec!["a".into(), "b".into()], Some("b".into()))
        );

        assert_eq!(
            select_pick(&mut world, Some("c"), cmd),
            ViewportPick::Entity("c".into())
        );
        assert_eq!(
            selected(&world),
            (vec!["a".into(), "b".into(), "c".into()], Some("c".into()))
        );

        // Ctrl-click toggles an already selected item off.
        assert_eq!(
            select_pick(&mut world, Some("b"), ctrl),
            ViewportPick::Entity("b".into())
        );
        assert_eq!(
            selected(&world),
            (vec!["a".into(), "c".into()], Some("c".into()))
        );
        assert_eq!(
            select_pick(&mut world, Some("a"), ctrl),
            ViewportPick::Entity("a".into())
        );
        assert_eq!(
            select_pick(&mut world, Some("c"), ctrl),
            ViewportPick::Empty
        );
        assert!(selected(&world).0.is_empty());

        // A fresh pick replaces multi selection; empty space clears it.
        select_pick(&mut world, Some("a"), UiModifiers::default());
        select_pick(&mut world, Some("b"), shift);
        assert_eq!(selected(&world).0.len(), 2);
        select_pick(&mut world, Some("c"), UiModifiers::default());
        assert_eq!(selected(&world), (vec!["c".to_string()], Some("c".into())));
        assert_eq!(
            select_pick(&mut world, None, UiModifiers::default()),
            ViewportPick::Empty
        );
        assert!(selected(&world).0.is_empty());
    }

    #[test]
    fn modal_transforms_apply_to_all_compatible_selected_objects() {
        let mut world = viewport_world();
        let mut scene = test_scene("a");
        add_box_entity(&mut scene, "b", [1.0, 0.0, 0.0]);
        scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some("fox".into()),
            label: Some("Fox".into()),
            path: "Models/Fox.glb".into(),
            transform: TransformDef {
                position: [0.0, 2.0, 0.0],
                ..Default::default()
            },
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(ignit_editor::Selection::multiple(["a", "fox", "b"]));
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let pointer = UiPoint::new(400.0, 300.0);
        let mut input = viewport_input(pointer);

        input.keys_pressed = vec![UiKey::Character('g')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('x'), UiKey::Character('2'), UiKey::Enter];
        viewport.handle_input(&mut world, &input);

        let transforms = |world: &World| {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            let entity = |id: &str| {
                document
                    .scene()
                    .entities
                    .iter()
                    .find(|entity| entity.id.as_deref() == Some(id))
                    .unwrap()
                    .transform
                    .clone()
            };
            (
                entity("a"),
                entity("b"),
                document.scene().models[0].transform.clone(),
            )
        };
        let (a, b, fox) = transforms(&world);
        assert!((a.position[0] - 2.0).abs() < 1.0e-5);
        assert!((b.position[0] - 3.0).abs() < 1.0e-5);
        assert!((fox.position[0] - 2.0).abs() < 1.0e-5);
        assert_eq!(fox.position[1], 2.0);

        input.keys_pressed = vec![UiKey::Character('r')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![
            UiKey::Character('y'),
            UiKey::Character('9'),
            UiKey::Character('0'),
            UiKey::Enter,
        ];
        viewport.handle_input(&mut world, &input);
        let (a, b, fox) = transforms(&world);
        for rotation in [a.rotation, b.rotation, fox.rotation] {
            assert!((rotation[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
            assert!((rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4);
        }

        input.keys_pressed = vec![UiKey::Character('s')];
        viewport.handle_input(&mut world, &input);
        input.keys_pressed = vec![UiKey::Character('2'), UiKey::Enter];
        viewport.handle_input(&mut world, &input);
        let (a, b, fox) = transforms(&world);
        assert_eq!(a.scale, [2.0, 2.0, 2.0]);
        assert_eq!(b.scale, [2.0, 2.0, 2.0]);
        assert_eq!(fox.scale, [2.0, 2.0, 2.0]);

        let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Scale object"));
        drop(shell);
        let (a, b, fox) = transforms(&world);
        assert_eq!(a.scale, [1.0, 1.0, 1.0]);
        assert_eq!(b.scale, [1.0, 1.0, 1.0]);
        assert_eq!(fox.scale, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn direct_drag_transforms_apply_to_all_selected_targets_as_one_edit() {
        let mut world = viewport_world();
        let mut scene = test_scene("a");
        add_box_entity(&mut scene, "b", [1.0, 0.0, 0.0]);
        scene.models.push(ignit_procgeo::scene::SceneModel {
            id: Some("fox".into()),
            label: Some("Fox".into()),
            path: "Models/Fox.glb".into(),
            transform: TransformDef {
                position: [0.0, 2.0, 0.0],
                ..Default::default()
            },
            import_adjustments: TransformDef::default(),
            material_overrides: Vec::new(),
        });
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(ignit_editor::Selection::multiple(["a", "fox", "b"]));
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        let input = viewport_input(UiPoint::new(400.0, 300.0));
        viewport.start_scene_drag(
            &mut world,
            "b",
            &input,
            SceneDragMode::Move,
            DragConstraint::Free,
            true,
        );
        let mut drag = viewport.scene_drag.clone().expect("scene drag");
        drag.moved = true;
        assert_eq!(drag.targets.len(), 3);

        assert!(apply_scene_drag_move(
            &mut world,
            &drag,
            Point3::new(3.0, 0.0, 0.0)
        ));
        let rotation = Quaternion::from_axis_angle(Vector3::unit_y(), Rad(0.5));
        assert!(apply_scene_drag_rotation(&mut world, &drag, rotation));
        assert!(apply_scene_drag_scale(
            &mut world,
            &drag,
            2.0,
            DragConstraint::Free,
            [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()],
        ));

        let snapshot = |world: &World| {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<crate::document::SceneEditorDocument>()
                .unwrap();
            let entities = document
                .scene()
                .entities
                .iter()
                .map(|entity| (entity.id.clone().unwrap(), entity.transform.clone()))
                .collect::<Vec<_>>();
            (entities, document.scene().models[0].transform.clone())
        };
        let (entities, fox) = snapshot(&world);
        let a = &entities.iter().find(|(id, _)| id == "a").unwrap().1;
        let b = &entities.iter().find(|(id, _)| id == "b").unwrap().1;
        assert!((a.position[0] - 2.0).abs() < 1.0e-5);
        assert!((b.position[0] - 3.0).abs() < 1.0e-5);
        assert!((fox.position[0] - 2.0).abs() < 1.0e-5);
        assert!((fox.position[1] - 2.0).abs() < 1.0e-5);
        for transform in [a, b, &fox] {
            assert_eq!(transform.scale, [2.0, 2.0, 2.0]);
            let q = transform_quaternion(transform.rotation);
            let rotated = q * Vector3::unit_x();
            let expected = rotation * Vector3::unit_x();
            assert!((rotated - expected).magnitude() < 1.0e-4);
        }
        commit_scene_drag(&mut world, &drag);
        let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
        assert_eq!(shell.undo().unwrap().as_deref(), Some("Move object"));
        drop(shell);
        let (entities, fox) = snapshot(&world);
        let a = &entities.iter().find(|(id, _)| id == "a").unwrap().1;
        let b = &entities.iter().find(|(id, _)| id == "b").unwrap().1;
        assert_eq!(a.position, [0.0, 0.0, 0.0]);
        assert_eq!(b.position, [1.0, 0.0, 0.0]);
        assert_eq!(a.scale, [1.0, 1.0, 1.0]);
        assert_eq!(b.scale, [1.0, 1.0, 1.0]);
        assert_eq!(fox.position, [0.0, 2.0, 0.0]);
        assert_eq!(fox.scale, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn focus_frames_entire_selection_and_isolate_follows_primary() {
        let mut world = World::new();
        let mut scene = test_scene("a");
        add_box_entity(&mut scene, "b", [10.0, 0.0, 0.0]);
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(crate::document::SceneEditorDocument::new(scene)),
            None,
        );
        shell.select(ignit_editor::Selection::multiple(["a", "b"]));
        world.insert_resource(shell);
        let mut viewport = SceneViewport::default();
        assert!(viewport.focus_selection(&world));
        assert!((viewport.orbit.target.x - 5.0).abs() < 0.01);

        assert_eq!(
            viewport.toggle_isolated_selection(&world).as_deref(),
            Some("b")
        );
        assert_eq!(viewport.isolated(), Some("b"));
        assert_eq!(viewport.toggle_isolated_selection(&world), None);
        assert_eq!(viewport.isolated(), None);
    }

    #[test]
    fn triangle_picking_prefers_the_nearest_surface() {
        let wall = Arc::new(
            SceneShape::Box {
                size: [4.0, 2.0, 1.0],
            }
            .generate(),
        );
        let floor = Arc::new(
            SceneShape::Box {
                size: [20.0, 1.0, 4.0],
            }
            .generate(),
        );
        let bounds = SceneModelPickBounds(vec![
            ModelPickBounds {
                id: "floor".into(),
                entity: None,
                parts: vec![ModelPartPickBounds {
                    mesh: floor,
                    local_min: Vector3::new(-10.0, -0.5, -2.0),
                    local_max: Vector3::new(10.0, 0.5, 2.0),
                    transforms: vec![MathTransform::new(
                        Vector3::new(0.0, 0.0, -3.0),
                        cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0),
                        Vector3::new(1.0, 1.0, 1.0),
                    )],
                }],
            },
            ModelPickBounds {
                id: "wall".into(),
                entity: None,
                parts: vec![ModelPartPickBounds {
                    mesh: wall,
                    local_min: Vector3::new(-2.0, -1.0, -0.5),
                    local_max: Vector3::new(2.0, 1.0, 0.5),
                    transforms: vec![MathTransform::new(
                        Vector3::new(0.0, 0.0, 2.0),
                        cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0),
                        Vector3::new(1.0, 1.0, 1.0),
                    )],
                }],
            },
        ]);
        let origin = Point3::new(0.0, 0.2, 10.0);
        let direction = Vector3::new(0.0, 0.0, -1.0);
        assert_eq!(
            raycast_targets(&bounds, origin, direction).as_deref(),
            Some("wall")
        );
        // Beside the wall the same ray reaches the floor behind it.
        let side_origin = Point3::new(5.0, 0.2, 10.0);
        let side_dir = Vector3::new(0.0, 0.0, -1.0);
        assert_eq!(
            raycast_targets(&bounds, side_origin, side_dir).as_deref(),
            Some("floor")
        );
    }
}
