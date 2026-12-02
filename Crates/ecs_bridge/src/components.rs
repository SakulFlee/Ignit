use ignit_macros::EditableFields;

use cgmath::{InnerSpace, Point3, Quaternion, Rad, Rotation as _, Rotation3, Vector2, Vector3};
use ignit_2d::{ShapeDescriptor, Vertex2D};
use ignit_ecs::Entity;

pub use ignit_math::Transform2D;

/// World-space position of an entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position(pub Point3<f32>);

impl Position {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self(Point3::new(x, y, z))
    }

    /// Offset position by a world-space delta.
    pub fn offset(&mut self, delta: Vector3<f32>) {
        self.0 += delta;
    }

    /// Offset position relative to the entity's orientation.
    /// `forward_amount` moves along the entity's forward axis.
    /// `right_amount` moves along the entity's right axis.
    /// `up_amount` moves along the entity's up axis.
    pub fn offset_view_aligned(
        &mut self,
        rotation: &Rotation,
        forward_amount: f32,
        right_amount: f32,
        up_amount: f32,
    ) {
        let (forward, right, up) = rotation.forward_right_up();
        self.0 += forward * forward_amount;
        self.0 += right * right_amount;
        self.0 += up * up_amount;
    }
}

impl Default for Position {
    fn default() -> Self {
        Self(Point3::new(0.0, 0.0, 0.0))
    }
}

/// World-space orientation of an entity, stored as a quaternion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rotation(pub Quaternion<f32>);

impl Rotation {
    /// Identity rotation (no orientation change).
    pub fn identity() -> Self {
        Self(Quaternion::new(1.0, 0.0, 0.0, 0.0))
    }

    /// Create a rotation that looks toward `target` from the origin,
    /// with the given `up` direction.
    pub fn look_at(target: Point3<f32>, up: Vector3<f32>) -> Self {
        let dir = Vector3::new(target.x, target.y, target.z).normalize();
        Self(Quaternion::look_at(dir, up))
    }

    /// Returns (forward, right, up) unit vectors from the rotation.
    ///
    /// Convention: forward = +X, right = +Z, up = +Y (matching the Camera's
    /// local-space basis for view matrix computation).
    pub fn forward_right_up(&self) -> (Vector3<f32>, Vector3<f32>, Vector3<f32>) {
        let forward = self.0 * Vector3::new(1.0, 0.0, 0.0);
        let right = self.0 * Vector3::new(0.0, 0.0, 1.0);
        let up = self.0 * Vector3::new(0.0, 1.0, 0.0);
        (forward.normalize(), right.normalize(), up.normalize())
    }

    /// Elevation of the forward axis in radians, in `[-π/2, π/2]`.
    pub fn pitch(&self) -> f32 {
        self.forward_right_up().0.y.clamp(-1.0, 1.0).asin()
    }

    /// Apply pitch rotation (around the local right axis).
    pub fn rotate_pitch(&mut self, delta: Rad<f32>) {
        let (_, right, _) = self.forward_right_up();
        let rotation = Quaternion::from_axis_angle(right, delta);
        self.0 = (rotation * self.0).normalize();
    }

    /// Apply pitch rotation while keeping the resulting elevation within
    /// `±limit`.
    ///
    /// Unlike [`Self::rotate_pitch`], this prevents the forward axis from
    /// crossing straight up or down, which would flip the up vector and make
    /// the view appear to roll/revolve around itself.
    pub fn rotate_pitch_clamped(&mut self, delta: Rad<f32>, limit: Rad<f32>) {
        let limit = limit.0.abs().min(std::f32::consts::FRAC_PI_2);
        let current_pitch = self.pitch();
        let clamped_delta = (current_pitch + delta.0).clamp(-limit, limit) - current_pitch;
        self.rotate_pitch(Rad(clamped_delta));
    }

    /// Apply yaw rotation (around the world Y axis).
    pub fn rotate_yaw(&mut self, delta: Rad<f32>) {
        let rotation = Quaternion::from_axis_angle(Vector3::unit_y(), delta);
        self.0 = (rotation * self.0).normalize();
    }

    /// Apply roll rotation (around the local forward axis).
    pub fn rotate_roll(&mut self, delta: Rad<f32>) {
        let (forward, _, _) = self.forward_right_up();
        let rotation = Quaternion::from_axis_angle(forward, delta);
        self.0 = (rotation * self.0).normalize();
    }
}

impl Default for Rotation {
    fn default() -> Self {
        Self::identity()
    }
}

// ---------------------------------------------------------------------------
// Camera ECS types
// ---------------------------------------------------------------------------

/// Camera-only properties (FOV, aspect ratio, clip planes, gamma).
/// Position and rotation come from separate `Position`/`Rotation` components.
#[derive(Debug, Clone, EditableFields)]
pub struct CameraDescriptor {
    pub label: String,
    pub aspect: f32,
    pub fovy: Rad<f32>,
    pub projection_mode: ignit_camera::ProjectionMode,
    pub ortho_height: f32,
    pub near: f32,
    pub far: f32,
    pub global_gamma: f32,
}

impl Default for CameraDescriptor {
    fn default() -> Self {
        Self {
            label: "Default".into(),
            aspect: 16.0 / 9.0,
            fovy: Rad(std::f32::consts::FRAC_PI_4),
            projection_mode: ignit_camera::ProjectionMode::Perspective,
            ortho_height: 10.0,
            near: 0.1,
            far: 10000.0,
            global_gamma: 2.2,
        }
    }
}

/// GPU camera marker — indicates this entity has a realized camera.
/// Actual GPU state is stored in `CameraStore` (indexed by entity.index).
/// This avoids temporary-borrow issues with `get_component_store`.
#[derive(Debug, Clone, Copy)]
pub struct CameraRealization;

/// Marks an entity as the active camera for rendering.
#[derive(Debug, Clone, Copy)]
pub struct ActiveCamera(pub Entity);

/// Dirty flag — set when position/rotation/camera-descriptor change.
/// Cleared by the realization system after GPU buffer update.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraDirty(pub bool);

impl CameraDirty {
    pub fn is_dirty(&self) -> bool {
        self.0
    }

    pub fn mark_dirty(&mut self) {
        self.0 = true;
    }

    pub fn clear(&mut self) {
        self.0 = false;
    }
}

// ---------------------------------------------------------------------------
// Model ECS types
// ---------------------------------------------------------------------------

use ulid::Ulid;

/// Model-only properties (mesh, materials). Instances are in a separate component.
#[derive(Debug, Clone, EditableFields)]
pub struct ModelDescriptor {
    pub label: String,
    #[editable(skip)]
    pub mesh: std::sync::Arc<ignit_mesh::MeshDescriptor>,
    #[editable(skip)]
    pub materials: Vec<std::sync::Arc<ignit_material_shader::MaterialShaderDescriptor>>,
}

impl ModelDescriptor {
    /// Compute a deterministic hash for GPU instancing deduplication.
    pub fn instance_hash(&self) -> Ulid {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        self.mesh.vertices.hash(&mut hasher);
        self.mesh.indices.hash(&mut hasher);
        for material in &self.materials {
            material.hash(&mut hasher);
        }
        let hash_u64 = hasher.finish();
        let bytes = [
            0,
            0,
            0,
            0,
            0,
            0,
            (hash_u64 >> 56) as u8,
            (hash_u64 >> 48) as u8,
            (hash_u64 >> 40) as u8,
            (hash_u64 >> 32) as u8,
            (hash_u64 >> 24) as u8,
            (hash_u64 >> 16) as u8,
            (hash_u64 >> 8) as u8,
            hash_u64 as u8,
            0,
            0,
        ];
        Ulid::from_bytes(bytes)
    }
}

/// Instance transforms for a model (ULID → Transform mapping).
/// Each entry represents one instance of the model at a different position/rotation/scale.
#[derive(Debug, Clone, Default)]
pub struct ModelInstances(pub hashbrown::HashMap<Ulid, ignit_math::Transform>);

impl ModelInstances {
    pub fn new() -> Self {
        Self(hashbrown::HashMap::new())
    }

    pub fn add_instance(&mut self, transform: ignit_math::Transform) -> Ulid {
        let ulid = Ulid::generate();
        self.0.insert(ulid, transform);
        ulid
    }

    pub fn remove_instance(&mut self, ulid: &Ulid) -> Option<ignit_math::Transform> {
        self.0.remove(ulid)
    }
}

/// GPU model state. Shared via `Arc`.
/// This is the "realization" link component.
#[derive(Debug, Clone)]
pub struct ModelRealization(pub std::sync::Arc<ignit_model::Model>);

/// Dirty flag — set when model descriptor or instances change.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelDirty(pub bool);

impl ModelDirty {
    pub fn is_dirty(&self) -> bool {
        self.0
    }

    pub fn mark_dirty(&mut self) {
        self.0 = true;
    }

    pub fn clear(&mut self) {
        self.0 = false;
    }
}

// ---------------------------------------------------------------------------
// Animation ECS types
// ---------------------------------------------------------------------------

/// Plays one animation clip on a skinned model entity.
#[derive(Debug, Clone)]
pub struct AnimationPlayer {
    pub clip: std::sync::Arc<ignit_animation::AnimationClip>,
    pub time: f32,
    pub speed: f32,
    pub looping: bool,
    pub playing: bool,
    /// Clip fading out after a [`Self::crossfade`].
    pub blend: Option<AnimationBlend>,
    /// Deformation path for this model.
    pub skinning: crate::SkinningMode,
}

/// Fading-out layer of an [`AnimationPlayer`].
#[derive(Debug, Clone)]
pub struct AnimationBlend {
    pub clip: std::sync::Arc<ignit_animation::AnimationClip>,
    pub time: f32,
    /// Fade progress in `0..=1`; the layer is dropped at `1`.
    pub progress: f32,
    /// Seconds the fade takes.
    pub duration: f32,
}

impl AnimationPlayer {
    pub fn new(clip: std::sync::Arc<ignit_animation::AnimationClip>) -> Self {
        Self {
            clip,
            time: 0.0,
            speed: 1.0,
            looping: true,
            playing: true,
            blend: None,
            skinning: crate::SkinningMode::Auto,
        }
    }

    /// Switches to `clip`, crossfading from the current one over `duration`.
    ///
    /// A duration of zero switches immediately.
    pub fn crossfade(
        &mut self,
        clip: std::sync::Arc<ignit_animation::AnimationClip>,
        duration: f32,
    ) {
        if duration <= f32::EPSILON {
            self.clip = clip;
            self.time = 0.0;
            self.blend = None;
            return;
        }

        let outgoing = std::mem::replace(&mut self.clip, clip);
        self.blend = Some(AnimationBlend {
            clip: outgoing,
            time: self.time,
            progress: 0.0,
            duration,
        });
        self.time = 0.0;
    }

    /// Starts or resumes playback.
    ///
    /// A non-looping clip that already reached its end restarts from the
    /// beginning, so pressing Play after the timer ran out plays it again.
    pub fn play(&mut self) {
        if !self.looping
            && self.clip.duration > 0.0
            && self.time >= self.clip.duration - f32::EPSILON
        {
            self.time = 0.0;
        }

        self.playing = true;
    }

    /// Pauses playback without changing the clip time.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Advances the clip time by `delta` seconds.
    pub fn advance(&mut self, delta: f32) {
        if !self.playing {
            return;
        }

        self.time = advance_clip_time(
            self.clip.duration,
            self.time,
            delta * self.speed,
            self.looping,
        );
        let finished = !self.looping
            && self.clip.duration > 0.0
            && self.time >= self.clip.duration - f32::EPSILON;

        if let Some(blend) = &mut self.blend {
            blend.time = advance_clip_time(
                blend.clip.duration,
                blend.time,
                delta * self.speed,
                self.looping,
            );
            blend.progress = (blend.progress + delta / blend.duration).clamp(0.0, 1.0);
            if blend.progress >= 1.0 {
                self.blend = None;
            }
        }

        if finished {
            self.playing = false;
        }
    }
}

fn advance_clip_time(duration: f32, time: f32, delta: f32, looping: bool) -> f32 {
    let time = time + delta;
    if looping && duration > f32::EPSILON {
        time.rem_euclid(duration)
    } else if duration > 0.0 {
        time.clamp(0.0, duration)
    } else {
        time
    }
}

/// All animation clips imported for a skinned model entity.
#[derive(Debug, Clone, Default)]
pub struct AnimationClips(pub Vec<std::sync::Arc<ignit_animation::AnimationClip>>);

impl AnimationClips {
    /// Finds a clip by name.
    pub fn find(&self, name: &str) -> Option<std::sync::Arc<ignit_animation::AnimationClip>> {
        self.0.iter().find(|clip| clip.name == name).cloned()
    }
}

/// Runtime skeleton state for an animated model entity.
#[derive(Debug, Clone)]
pub struct SkeletonComponent(pub ignit_animation::Skeleton);

/// Per-vertex joint indices and weights for CPU skinning.
#[derive(Debug, Clone)]
pub struct SkinComponent(pub std::sync::Arc<ignit_animation::SkinData>);

// ---------------------------------------------------------------------------
// Light ECS types
// ---------------------------------------------------------------------------

/// Light-only properties (type, color, direction).
/// Position comes from the Position component on the entity.
#[derive(Debug, Clone, EditableFields)]
pub struct LightDescriptor {
    #[editable(skip)]
    pub light_type: ignit_light::LightType,
    pub color: cgmath::Vector3<f32>,
    pub direction: cgmath::Vector3<f32>,
    /// Point/spot influence radius in world units. Ignored for directional lights.
    pub range: f32,
}

impl LightDescriptor {
    /// Human-readable light subtype for debug overlays.
    pub fn kind_label(&self) -> &'static str {
        match &self.light_type {
            ignit_light::LightType::Point { .. } => "Point",
            ignit_light::LightType::Directional { .. } => "Directional",
            ignit_light::LightType::Spot { .. } => "Spot",
        }
    }

    pub fn new_point(color: cgmath::Vector3<f32>, intensity: f32) -> Self {
        Self {
            light_type: ignit_light::LightType::Point { intensity },
            color,
            direction: cgmath::Vector3::new(0.0, -1.0, 0.0),
            range: ignit_light::DEFAULT_LIGHT_RANGE,
        }
    }

    pub fn new_directional(
        direction: cgmath::Vector3<f32>,
        color: cgmath::Vector3<f32>,
        intensity: f32,
    ) -> Self {
        Self {
            light_type: ignit_light::LightType::Directional { intensity },
            color,
            direction,
            range: ignit_light::DEFAULT_LIGHT_RANGE,
        }
    }

    pub fn new_spot(
        color: cgmath::Vector3<f32>,
        intensity: f32,
        direction: cgmath::Vector3<f32>,
        inner_cone_angle: f32,
        outer_cone_angle: f32,
    ) -> Self {
        Self {
            light_type: ignit_light::LightType::Spot {
                intensity,
                inner_cone_angle,
                outer_cone_angle,
            },
            color,
            direction,
            range: ignit_light::DEFAULT_LIGHT_RANGE,
        }
    }

    /// Sets the point/spot influence radius in world units.
    pub fn with_range(mut self, range: f32) -> Self {
        self.range = range.max(0.0);
        self
    }
}

/// Dirty flag — set when light properties change.
#[derive(Debug, Clone, Copy, Default)]
pub struct LightDirty(pub bool);

impl LightDirty {
    pub fn is_dirty(&self) -> bool {
        self.0
    }

    pub fn mark_dirty(&mut self) {
        self.0 = true;
    }

    pub fn clear(&mut self) {
        self.0 = false;
    }
}

/// Stable index into the GPU light storage buffer.
/// Assigned once when the light is first realized; persists across frames.
#[derive(Debug, Clone, Copy, Default)]
pub struct LightSlotIndex(pub u32);

/// Dirty flag for shadow map invalidation.
/// Set when a light's position, direction, or properties change,
/// indicating that its shadow maps need to be re-rendered.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShadowDirtyFlag(pub bool);

impl ShadowDirtyFlag {
    pub fn is_dirty(&self) -> bool {
        self.0
    }

    pub fn mark_dirty(&mut self) {
        self.0 = true;
    }

    pub fn clear(&mut self) {
        self.0 = false;
    }
}

/// Cached previous position of a light entity.
/// Compared each frame against the current `Position` to detect movement
/// and trigger shadow map invalidation.
#[derive(Debug, Clone, Copy)]
pub struct PrevPosition(pub cgmath::Point3<f32>);

impl Default for PrevPosition {
    fn default() -> Self {
        Self(cgmath::Point3::new(0.0, 0.0, 0.0))
    }
}

// ---------------------------------------------------------------------------
// 2D scene types
// ---------------------------------------------------------------------------

/// A renderable 2D shape attached to an entity with a [`Transform2D`].
///
/// `size` is the shape's local-space extent in world units. `pivot` is
/// normalized to the shape's bounds: `(0.5, 0.5)` is the center, `(0.0, 0.0)`
/// is the top-left corner, and `(1.0, 1.0)` is the bottom-right corner.
#[derive(Debug, Clone)]
pub struct Shape2D {
    pub descriptor: ShapeDescriptor,
    pub size: Vector2<f32>,
    pub pivot: Vector2<f32>,
    /// Draw order; lower values render first.
    pub z: f32,
    pub visible: bool,
}

impl Shape2D {
    pub fn new(descriptor: ShapeDescriptor, size: Vector2<f32>) -> Self {
        Self {
            descriptor,
            size,
            pivot: Vector2::new(0.5, 0.5),
            z: 0.0,
            visible: true,
        }
    }

    pub fn quad(size: Vector2<f32>, color: [f32; 4]) -> Self {
        Self::new(ShapeDescriptor::solid_quad(color), size)
    }

    pub fn triangle(size: Vector2<f32>, color: [f32; 4]) -> Self {
        Self::new(ShapeDescriptor::solid_triangle(color), size)
    }

    pub fn circle(radius: f32, color: [f32; 4]) -> Self {
        Self::new(
            ShapeDescriptor::solid_circle(color),
            Vector2::new(radius * 2.0, radius * 2.0),
        )
    }

    pub fn polygon(edges: u32, size: Vector2<f32>, color: [f32; 4]) -> Self {
        Self::new(ShapeDescriptor::solid_polygon(edges, color), size)
    }

    pub fn with_pivot(mut self, pivot: Vector2<f32>) -> Self {
        self.pivot = pivot;
        self
    }

    pub fn with_z(mut self, z: f32) -> Self {
        self.z = z;
        self
    }

    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }

    /// Generate local-space vertices, offset so the shape's pivot is at the
    /// local origin.
    pub fn vertices(&self) -> Vec<Vertex2D> {
        let mut vertices =
            ignit_2d::shape::generate_shape_vertices(&self.descriptor, self.size.x, self.size.y);

        let offset_x = (0.5 - self.pivot.x) * self.size.x;
        let offset_y = (0.5 - self.pivot.y) * self.size.y;
        for vertex in &mut vertices {
            vertex.position[0] += offset_x;
            vertex.position[1] += offset_y;
        }

        vertices
    }
}

/// A 2D camera component.
#[derive(Debug, Clone)]
pub struct Camera2DComponent(pub ignit_2d::Camera2D);

/// The ECS resource that selects the active 2D camera entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveCamera2D(pub Entity);

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn identity_rotation() {
        let rot = Rotation::identity();
        let (f, r, u) = rot.forward_right_up();
        assert!((f - Vector3::new(1.0, 0.0, 0.0)).magnitude() < 0.001);
        assert!((r - Vector3::new(0.0, 0.0, 1.0)).magnitude() < 0.001);
        assert!((u - Vector3::new(0.0, 1.0, 0.0)).magnitude() < 0.001);
    }

    #[test]
    fn yaw_90_degrees() {
        let mut rot = Rotation::identity();
        rot.rotate_yaw(Rad(FRAC_PI_2));
        let (f, r, u) = rot.forward_right_up();
        // After 90° yaw, forward (originally +X) rotates to -Z
        assert!(f.z.abs() > 0.9, "forward.z should be near ±1, got {}", f.z);
        assert!(f.y.abs() < 0.01, "forward.y should be near 0, got {}", f.y);
        // Right (originally +Z) rotates to +X
        assert!(r.x.abs() > 0.9, "right.x should be near ±1, got {}", r.x);
        // Up should remain roughly Y-up
        assert!(u.y.abs() > 0.9, "up.y should be near ±1, got {}", u.y);
    }

    #[test]
    fn pitch_90_degrees() {
        let mut rot = Rotation::identity();
        rot.rotate_pitch(Rad(FRAC_PI_2));
        let (f, r, _u) = rot.forward_right_up();
        // After 90° pitch (rotation around +Z), forward (+X) rotates to +Y
        assert!(f.y.abs() > 0.9, "forward.y should be near ±1, got {}", f.y);
        assert!(f.x.abs() < 0.01, "forward.x should be near 0, got {}", f.x);
        // Right (+Z) is unchanged by rotation around Z
        assert!(r.z.abs() > 0.9, "right.z should be near ±1, got {}", r.z);
    }

    #[test]
    fn clamped_pitch_stops_before_vertical() {
        let limit = Rad(1.0);
        let mut rot = Rotation::identity();

        for _ in 0..10 {
            rot.rotate_pitch_clamped(Rad(1.0), limit);
            assert!(rot.pitch() <= limit.0 + 1e-5);
        }
        assert!((rot.pitch() - limit.0).abs() < 1e-4);

        let mut rot = Rotation::identity();
        for _ in 0..10 {
            rot.rotate_pitch_clamped(Rad(-1.0), limit);
            assert!(rot.pitch() >= -limit.0 - 1e-5);
        }
        assert!((rot.pitch() + limit.0).abs() < 1e-4);
    }

    #[test]
    fn clamped_pitch_preserves_heading() {
        let mut rot = Rotation::identity();
        rot.rotate_yaw(Rad(FRAC_PI_2));
        let (before, _, _) = rot.forward_right_up();

        rot.rotate_pitch_clamped(Rad(5.0), Rad(1.0));

        let (after, _, _) = rot.forward_right_up();
        let before_heading = Vector3::new(before.x, 0.0, before.z).normalize();
        let after_heading = Vector3::new(after.x, 0.0, after.z).normalize();
        assert!((before_heading - after_heading).magnitude() < 1e-4);
    }

    #[test]
    fn position_offset_view_aligned() {
        let mut pos = Position::new(0.0, 0.0, 0.0);
        let rot = Rotation::identity();
        pos.offset_view_aligned(&rot, 1.0, 0.0, 0.0);
        // Forward is +X for identity, so moving forward 1.0 should go to x=1.0
        assert!(
            (pos.0.x - 1.0).abs() < 0.001,
            "Expected x=1.0, got {}",
            pos.0.x
        );
    }

    #[test]
    fn rotate_roll() {
        let mut rot = Rotation::identity();
        rot.rotate_roll(Rad(FRAC_PI_2));
        let (f, _r, u) = rot.forward_right_up();
        // After 90° roll (rotation around forward/+X), forward is unchanged
        assert!(f.x.abs() > 0.9, "forward.x should be near ±1, got {}", f.x);
        // Up rotates toward -Z
        assert!(u.z.abs() > 0.9, "up.z should be near ±1, got {}", u.z);
    }

    #[test]
    fn instance_hash_deterministic() {
        use ignit_mesh::MeshDescriptor;
        use std::sync::Arc;

        let mesh = Arc::new(MeshDescriptor::new(vec![], vec![]));
        let mat = Arc::new(ignit_material_shader::MaterialShaderDescriptor::default());

        let desc1 = ModelDescriptor {
            label: "test".into(),
            mesh: mesh.clone(),
            materials: vec![mat.clone()],
        };
        let desc2 = ModelDescriptor {
            label: "test".into(),
            mesh: mesh.clone(),
            materials: vec![mat.clone()],
        };

        assert_eq!(desc1.instance_hash(), desc2.instance_hash());
    }

    #[test]
    fn instance_hash_different_inputs() {
        use ignit_mesh::MeshDescriptor;
        use std::sync::Arc;

        let mesh1 = Arc::new(MeshDescriptor::new(vec![], vec![0]));
        let mesh2 = Arc::new(MeshDescriptor::new(vec![], vec![1]));

        let desc1 = ModelDescriptor {
            label: "test".into(),
            mesh: mesh1,
            materials: vec![],
        };
        let desc2 = ModelDescriptor {
            label: "test".into(),
            mesh: mesh2,
            materials: vec![],
        };

        assert_ne!(desc1.instance_hash(), desc2.instance_hash());
    }

    #[test]
    fn animation_player_loops_and_clamps() {
        use std::sync::Arc;

        let clip = Arc::new(ignit_animation::AnimationClip {
            name: "test".into(),
            duration: 2.0,
            channels: Vec::new(),
        });
        let mut player = AnimationPlayer::new(clip);

        player.advance(2.5);
        assert!((player.time - 0.5).abs() < 1e-6);

        player.looping = false;
        player.advance(3.0);
        assert!((player.time - 2.0).abs() < 1e-6);
    }

    fn clip(name: &str, duration: f32) -> std::sync::Arc<ignit_animation::AnimationClip> {
        std::sync::Arc::new(ignit_animation::AnimationClip {
            name: name.into(),
            duration,
            channels: Vec::new(),
        })
    }

    #[test]
    fn crossfade_keeps_the_outgoing_clip_until_it_fades() {
        let mut player = AnimationPlayer::new(clip("idle", 2.0));
        player.time = 0.75;

        player.crossfade(clip("walk", 1.0), 0.5);

        assert_eq!(player.clip.name, "walk");
        assert_eq!(player.time, 0.0);
        let blend = player.blend.as_ref().expect("outgoing layer");
        assert_eq!(blend.clip.name, "idle");
        assert!((blend.time - 0.75).abs() < 1e-6);
        assert_eq!(blend.progress, 0.0);

        player.advance(0.25);
        let blend = player.blend.as_ref().expect("still fading");
        assert!((blend.progress - 0.5).abs() < 1e-6);
        assert!((player.time - 0.25).abs() < 1e-6);
        assert!((blend.time - 1.0).abs() < 1e-6);

        player.advance(0.25);
        assert!(player.blend.is_none());
    }

    #[test]
    fn zero_duration_crossfade_switches_immediately() {
        let mut player = AnimationPlayer::new(clip("idle", 2.0));
        player.time = 1.0;

        player.crossfade(clip("walk", 1.0), 0.0);

        assert_eq!(player.clip.name, "walk");
        assert_eq!(player.time, 0.0);
        assert!(player.blend.is_none());
    }

    #[test]
    fn a_finished_non_looping_clip_stops_and_restarts_from_zero() {
        let mut player = AnimationPlayer::new(clip("once", 1.0));
        player.looping = false;

        player.advance(2.0);
        assert!((player.time - 1.0).abs() < 1e-6);
        assert!(!player.playing, "a finished one-shot stops");

        player.play();
        assert!(player.playing);
        assert_eq!(player.time, 0.0);
    }

    #[test]
    fn play_does_not_rewind_a_looping_clip() {
        let mut player = AnimationPlayer::new(clip("loop", 1.0));
        player.time = 1.0;

        player.play();

        assert!(player.playing);
        assert_eq!(player.time, 1.0);
    }

    #[test]
    fn pause_keeps_the_current_time() {
        let mut player = AnimationPlayer::new(clip("clip", 2.0));
        player.time = 0.4;

        player.pause();

        assert!(!player.playing);
        assert!((player.time - 0.4).abs() < 1e-6);
    }

    #[test]
    fn animation_players_default_to_auto_skinning() {
        let player = AnimationPlayer::new(clip("idle", 1.0));

        assert_eq!(player.skinning, crate::SkinningMode::Auto);
    }

    #[test]
    fn animation_clips_find_by_name() {
        let clips = AnimationClips(vec![clip("idle", 1.0), clip("walk", 1.0)]);

        assert_eq!(
            clips.find("walk").map(|clip| clip.name.clone()).as_deref(),
            Some("walk")
        );
        assert!(clips.find("run").is_none());
    }
}
