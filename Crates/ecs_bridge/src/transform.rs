//! Local/world transform hierarchy, named slots, and runtime attachments.
//!
//! Ordinary scene entities can either keep using [`Position`] and [`Rotation`]
//! directly, or opt into a hierarchy by attaching [`LocalTransform`] and joining
//! the ECS [`Parent`](ignit_ecs::Parent)/[`Children`](ignit_ecs::Children)
//! tree. Entities in the hierarchy receive a computed [`GlobalTransform`], and
//! their [`Position`]/[`Rotation`] components are updated as a world-space cache
//! for systems that read them directly.
//!
//! Runtime relationships use [slots](Slots) and [`Attachment`]. A host entity
//! can own any number of named slots. Each slot is either relative to the host
//! frame or anchored to a named skeleton joint. An attached entity follows a
//! slot without changing the scene hierarchy, and an entity may expose its own
//! slots while attached, forming chains such as horse → rider → hand → weapon.

use std::collections::{HashMap, HashSet};

use cgmath::{InnerSpace, Matrix4, Point3, Quaternion, SquareMatrix, Vector3, Zero};
use ignit_ecs::hierarchy::{
    add_child, ancestors, clean_hierarchy, descendants, detach_from_parent, would_create_cycle,
};
use ignit_ecs::{Entity, Parent, World};
pub use ignit_math::Transform;

use crate::{
    CameraDescriptor, CameraDirty, ModelDescriptor, ModelDirty, ModelInstances, Position, Rotation,
    SkeletonComponent,
};

/// Per-axis inheritance mask applied when a child or attachment follows a
/// parent frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformInheritance {
    /// Inherit the parent translation.
    pub translation: bool,
    /// Inherit the parent rotation.
    pub rotation: bool,
    /// Inherit the parent scale.
    pub scale: bool,
}

impl TransformInheritance {
    /// Inherit translation, rotation, and scale.
    pub const FULL: Self = Self {
        translation: true,
        rotation: true,
        scale: true,
    };

    /// Inherit nothing; the local transform is used as a world transform.
    pub const NONE: Self = Self {
        translation: false,
        rotation: false,
        scale: false,
    };

    /// Sets whether translation is inherited.
    pub fn with_translation(mut self, inherit: bool) -> Self {
        self.translation = inherit;
        self
    }

    /// Sets whether rotation is inherited.
    pub fn with_rotation(mut self, inherit: bool) -> Self {
        self.rotation = inherit;
        self
    }

    /// Sets whether scale is inherited.
    pub fn with_scale(mut self, inherit: bool) -> Self {
        self.scale = inherit;
        self
    }
}

impl Default for TransformInheritance {
    fn default() -> Self {
        Self::FULL
    }
}

/// Local transform of a scene node, relative to its parent or attachment
/// frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalTransform(pub Transform);

impl LocalTransform {
    /// Wraps a transform as a local node transform.
    pub fn new(transform: Transform) -> Self {
        Self(transform)
    }

    /// Returns the identity local transform.
    pub fn identity() -> Self {
        Self(Transform::identity())
    }

    /// Returns the wrapped transform.
    pub fn transform(&self) -> Transform {
        self.0
    }
}

impl Default for LocalTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl From<Transform> for LocalTransform {
    fn from(transform: Transform) -> Self {
        Self(transform)
    }
}

/// Computed world-space transform of an entity in the transform hierarchy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform {
    matrix: Matrix4<f32>,
}

impl GlobalTransform {
    /// Builds a world transform from the identity matrix.
    pub fn identity() -> Self {
        Self {
            matrix: Matrix4::from_scale(1.0),
        }
    }

    /// Wraps a world-space 4x4 matrix.
    pub fn from_matrix(matrix: Matrix4<f32>) -> Self {
        Self { matrix }
    }

    /// Builds the world transform from a translation/rotation/scale tuple.
    pub fn from_transform(transform: Transform) -> Self {
        Self::from_matrix(transform.to_matrix())
    }

    /// Returns the underlying column-major matrix.
    pub fn matrix(&self) -> Matrix4<f32> {
        self.matrix
    }

    /// Decomposes the matrix into position, rotation, and scale.
    ///
    /// Parent non-uniform scale combined with rotation produces shear that a
    /// TRS tuple cannot represent exactly; use [`Self::matrix`] when composing
    /// further transforms.
    pub fn decompose(&self) -> Transform {
        Transform::from_matrix(self.matrix)
    }

    /// Returns the world-space translation.
    pub fn position(&self) -> Point3<f32> {
        let position = self.matrix.w;
        Point3::new(position.x, position.y, position.z)
    }

    /// Returns the decomposed world-space rotation.
    pub fn rotation(&self) -> Quaternion<f32> {
        self.decompose().rotation
    }

    /// Returns the decomposed per-axis world scale.
    pub fn scale(&self) -> Vector3<f32> {
        self.decompose().scale
    }

    /// Transforms a point from local space into world space.
    pub fn transform_point(&self, point: Vector3<f32>) -> Vector3<f32> {
        let point = self.matrix * point.extend(1.0);
        Vector3::new(point.x, point.y, point.z)
    }

    /// Multiplies this world transform by a local transform.
    pub fn mul_transform(&self, local: &Transform) -> Self {
        Self::from_matrix(self.matrix * local.to_matrix())
    }

    /// Computes the exact matrix inverse, or `None` when the transform is
    /// degenerate.
    pub fn inverse(&self) -> Option<Self> {
        self.matrix.invert().map(Self::from_matrix)
    }
}

impl Default for GlobalTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl From<Transform> for GlobalTransform {
    fn from(transform: Transform) -> Self {
        Self::from_transform(transform)
    }
}

impl From<GlobalTransform> for Transform {
    fn from(transform: GlobalTransform) -> Self {
        transform.decompose()
    }
}

/// Where a named slot resolves its base frame from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SlotAnchor {
    /// Relative to the owning entity's world transform.
    #[default]
    Host,
    /// Anchored to a named joint in the owning entity's skeleton.
    ///
    /// The slot transform is applied after the joint's world transform, and
    /// the entity's own world transform is applied around the skeleton.
    Joint(String),
}

/// One named frame owned by an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    /// Local offset from the anchor frame.
    pub transform: Transform,
    /// Which frame the offset is measured from.
    pub anchor: SlotAnchor,
}

impl Slot {
    /// Creates a slot relative to the owning entity's world transform.
    pub fn host(transform: Transform) -> Self {
        Self {
            transform,
            anchor: SlotAnchor::Host,
        }
    }

    /// Creates a slot anchored to a named skeleton joint.
    pub fn joint(transform: Transform, joint: impl Into<String>) -> Self {
        Self {
            transform,
            anchor: SlotAnchor::Joint(joint.into()),
        }
    }
}

/// Named frames owned by an entity.
///
/// Each name is unique within the host, and a host may own any number of
/// slots. Multiple attachments may reference the same slot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slots(pub hashbrown::HashMap<String, Slot>);

impl Slots {
    /// Creates an empty slot collection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a named slot, returning the previous slot.
    pub fn insert(&mut self, name: impl Into<String>, slot: Slot) -> Option<Slot> {
        self.0.insert(name.into(), slot)
    }

    /// Removes a named slot.
    pub fn remove(&mut self, name: &str) -> Option<Slot> {
        self.0.remove(name)
    }

    /// Returns a named slot.
    pub fn get(&self, name: &str) -> Option<&Slot> {
        self.0.get(name)
    }

    /// Whether the host owns a slot with this name.
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// Number of slots owned by the host.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the host owns no slots.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Iterates over `(name, slot)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Slot)> {
        self.0.iter()
    }
}

/// Runtime follower relationship to a slot on another entity.
///
/// The attached entity computes its world transform from the target slot and
/// [`local`](Self::local) offset without changing its scene parent. An entity
/// should have at most one active attachment; attach through
/// [`attach_to_slot`] so the single-authority and cycle rules are applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    /// Entity that owns the target slot.
    pub target: Entity,
    /// Name of the target slot on `target`.
    pub slot: String,
    /// Offset from the slot frame.
    pub local: Transform,
    /// Which components of the slot world frame are inherited.
    pub inheritance: TransformInheritance,
}

impl Attachment {
    /// Creates an attachment with an identity offset and full inheritance.
    pub fn new(target: Entity, slot: impl Into<String>) -> Self {
        Self {
            target,
            slot: slot.into(),
            local: Transform::identity(),
            inheritance: TransformInheritance::FULL,
        }
    }

    /// Sets the local offset from the slot frame.
    pub fn with_local(mut self, local: Transform) -> Self {
        self.local = local;
        self
    }

    /// Sets the inheritance mask.
    pub fn with_inheritance(mut self, inheritance: TransformInheritance) -> Self {
        self.inheritance = inheritance;
        self
    }
}

/// Reads the world-space transform of an entity.
///
/// Participating hierarchy entities have a [`GlobalTransform`]; other entities
/// fall back to the side-effect transform stored in [`Position`] and
/// [`Rotation`].
pub fn world_transform(world: &World, entity: &Entity) -> Transform {
    world_global_transform(world, entity).decompose()
}

/// Reads the world-space transform of an entity as a matrix-backed
/// [`GlobalTransform`].
///
/// This preserves shear from nested non-uniform scale that a TRS decomposition
/// would discard.
pub fn world_global_transform(world: &World, entity: &Entity) -> GlobalTransform {
    if let Some(global) = world
        .get_component_store::<GlobalTransform>()
        .and_then(|store| store.get_component(entity.index).copied())
    {
        return global;
    }
    GlobalTransform::from_transform(position_rotation_transform(world, entity))
}

fn position_rotation_transform(world: &World, entity: &Entity) -> Transform {
    let position = world
        .get_component_store::<Position>()
        .and_then(|store| store.get_component(entity.index).copied())
        .map(|position| Vector3::new(position.0.x, position.0.y, position.0.z))
        .unwrap_or_else(Vector3::zero);
    let rotation = world
        .get_component_store::<Rotation>()
        .and_then(|store| store.get_component(entity.index).copied())
        .map(|rotation| rotation.0)
        .unwrap_or_else(|| Quaternion::new(1.0, 0.0, 0.0, 0.0));
    Transform::new(position, rotation, Vector3::new(1.0, 1.0, 1.0))
}

fn model_instance_transform(world: &World, entity: &Entity) -> Option<Transform> {
    let store = world.get_component_store::<ModelInstances>()?;
    let instances = store.get_component(entity.index)?;
    instances
        .0
        .keys()
        .min()
        .and_then(|key| instances.0.get(key))
        .copied()
}

/// Returns the node's world transform for hierarchy operations, treating a
/// root model whose placement lives only in `ModelInstances` as identity.
fn node_global_transform(world: &World, entity: &Entity) -> GlobalTransform {
    if let Some(global) = world
        .get_component_store::<GlobalTransform>()
        .and_then(|store| store.get_component(entity.index).copied())
    {
        return global;
    }
    if world
        .get_component_store::<ModelInstances>()
        .is_some_and(|store| store.get_component(entity.index).is_some())
    {
        return GlobalTransform::identity();
    }
    GlobalTransform::from_transform(position_rotation_transform(world, entity))
}

fn local_source(snapshot: &Snapshot, index: usize, root: bool) -> Transform {
    if let Some(local) = snapshot.locals.get(&index) {
        return *local;
    }
    if root {
        // A model placed only through ModelInstances keeps its node transform
        // at identity; the instance placement is composed at resolution.
        if snapshot.model_instances.contains_key(&index) {
            return Transform::identity();
        }
        if let Some(world) = snapshot.world_fallbacks.get(&index) {
            return *world;
        }
    }
    Transform::identity()
}

fn inherited_transform(
    parent: &GlobalTransform,
    local: Transform,
    inheritance: TransformInheritance,
) -> GlobalTransform {
    if inheritance == TransformInheritance::FULL {
        return parent.mul_transform(&local);
    }

    let parent_trs = parent.decompose();
    let position = if inheritance.translation {
        parent.transform_point(local.position)
    } else {
        local.position
    };
    let rotation = if inheritance.rotation {
        (parent_trs.rotation * local.rotation).normalize()
    } else {
        local.rotation
    };
    let scale = if inheritance.scale {
        Vector3::new(
            parent_trs.scale.x * local.scale.x,
            parent_trs.scale.y * local.scale.y,
            parent_trs.scale.z * local.scale.z,
        )
    } else {
        local.scale
    };
    GlobalTransform::from_transform(Transform::new(position, rotation, scale))
}

struct Snapshot {
    alive: HashMap<usize, Entity>,
    locals: HashMap<usize, Transform>,
    world_fallbacks: HashMap<usize, Transform>,
    parents: HashMap<usize, Entity>,
    attachments: HashMap<usize, Attachment>,
    slots: HashMap<usize, Slots>,
    skeleton_joints: HashMap<usize, HashMap<String, Matrix4<f32>>>,
    model_instances: HashMap<usize, Transform>,
    previous_globals: HashMap<usize, GlobalTransform>,
    children_entities: HashSet<usize>,
    stale_attachments: Vec<Entity>,
}

fn collect_snapshot(world: &World) -> Snapshot {
    let alive: HashMap<usize, Entity> = world
        .entities()
        .map(|entity| (entity.index, entity))
        .collect();
    let mut snapshot = Snapshot {
        alive,
        locals: HashMap::new(),
        world_fallbacks: HashMap::new(),
        parents: HashMap::new(),
        attachments: HashMap::new(),
        slots: HashMap::new(),
        skeleton_joints: HashMap::new(),
        model_instances: HashMap::new(),
        previous_globals: HashMap::new(),
        children_entities: HashSet::new(),
        stale_attachments: Vec::new(),
    };

    if let Some(store) = world.get_component_store::<LocalTransform>() {
        for &entity in &store.dense {
            if let Some(local) = store.get_component(entity) {
                snapshot.locals.insert(entity, local.0);
            }
        }
    }

    let positions = world.get_component_store::<Position>();
    let rotations = world.get_component_store::<Rotation>();
    for &index in snapshot.alive.keys() {
        if let Some(store) = positions.as_ref()
            && let Some(position) = store.get_component(index)
        {
            let rotation = rotations
                .as_ref()
                .and_then(|store| store.get_component(index))
                .map(|rotation| rotation.0)
                .unwrap_or_else(|| Quaternion::new(1.0, 0.0, 0.0, 0.0));
            snapshot.world_fallbacks.insert(
                index,
                Transform::new(
                    Vector3::new(position.0.x, position.0.y, position.0.z),
                    rotation,
                    Vector3::new(1.0, 1.0, 1.0),
                ),
            );
        }
    }

    if let Some(store) = world.get_component_store::<Parent>() {
        for &index in snapshot.alive.keys() {
            if let Some(parent) = store.get_component(index) {
                snapshot.parents.insert(index, parent.0);
            }
        }
    }

    if let Some(store) = world.get_component_store::<Attachment>() {
        for &index in snapshot.alive.keys() {
            if let Some(attachment) = store.get_component(index).cloned() {
                if snapshot.alive.contains_key(&attachment.target.index)
                    && snapshot.alive[&attachment.target.index] == attachment.target
                {
                    snapshot.attachments.insert(index, attachment);
                } else {
                    snapshot.stale_attachments.push(snapshot.alive[&index]);
                }
            }
        }
    }

    if let Some(store) = world.get_component_store::<Slots>() {
        for &index in snapshot.alive.keys() {
            if let Some(slots) = store.get_component(index) {
                snapshot.slots.insert(index, slots.clone());
            }
        }
    }

    if let Some(store) = world.get_component_store::<SkeletonComponent>() {
        for &index in snapshot.alive.keys() {
            if let Some(skeleton) = store.get_component(index) {
                let joints = skeleton
                    .0
                    .joints()
                    .iter()
                    .map(|joint| (joint.name.clone(), joint.world))
                    .collect();
                snapshot.skeleton_joints.insert(index, joints);
            }
        }
    }

    if let Some(store) = world.get_component_store::<ModelInstances>() {
        for &index in snapshot.alive.keys() {
            if let Some(instances) = store.get_component(index)
                && let Some(transform) = instances
                    .0
                    .keys()
                    .min()
                    .and_then(|key| instances.0.get(key))
            {
                snapshot.model_instances.insert(index, *transform);
            }
        }
    }

    if let Some(store) = world.get_component_store::<GlobalTransform>() {
        for &index in snapshot.alive.keys() {
            if let Some(global) = store.get_component(index) {
                snapshot.previous_globals.insert(index, *global);
            }
        }
    }

    if let Some(store) = world.get_component_store::<ignit_ecs::Children>() {
        for &index in snapshot.alive.keys() {
            if store.get_component(index).is_some() {
                snapshot.children_entities.insert(index);
            }
        }
    }

    snapshot
}

struct Resolver<'a> {
    snapshot: &'a Snapshot,
    values: HashMap<usize, GlobalTransform>,
    visiting: HashSet<usize>,
}

impl<'a> Resolver<'a> {
    fn new(snapshot: &'a Snapshot) -> Self {
        Self {
            snapshot,
            values: HashMap::new(),
            visiting: HashSet::new(),
        }
    }

    fn resolve(&mut self, index: usize) -> GlobalTransform {
        if let Some(value) = self.values.get(&index) {
            return *value;
        }
        if !self.visiting.insert(index) {
            return GlobalTransform::identity();
        }

        let result = if let Some(attachment) = self.snapshot.attachments.get(&index) {
            let target = self.resolve(attachment.target.index);
            self.slot_world_from(target, attachment.target.index, &attachment.slot)
                .map(|slot| inherited_transform(&slot, attachment.local, attachment.inheritance))
                .unwrap_or_else(|| self.root_or_local(index))
        } else if let Some(parent) = self.snapshot.parents.get(&index) {
            let parent_index = parent.index;
            if self
                .snapshot
                .alive
                .get(&parent_index)
                .is_some_and(|entity| *entity == *parent)
            {
                let parent_world = self.resolve(parent_index);
                let local = local_source(self.snapshot, index, false);
                parent_world.mul_transform(&local)
            } else {
                self.root_or_local(index)
            }
        } else {
            self.root_or_local(index)
        };

        self.visiting.remove(&index);
        self.values.insert(index, result);
        result
    }

    fn root_or_local(&mut self, index: usize) -> GlobalTransform {
        GlobalTransform::from_transform(local_source(self.snapshot, index, true))
    }

    fn slot_world_from(
        &self,
        host_node_world: GlobalTransform,
        host_index: usize,
        slot_name: &str,
    ) -> Option<GlobalTransform> {
        let slot = self.snapshot.slots.get(&host_index)?.get(slot_name)?;
        let host_world = if let Some(instance) = self.snapshot.model_instances.get(&host_index) {
            host_node_world.mul_transform(instance)
        } else {
            host_node_world
        };
        let base = match &slot.anchor {
            SlotAnchor::Host => host_world,
            SlotAnchor::Joint(joint_name) => {
                let joint_world = *self
                    .snapshot
                    .skeleton_joints
                    .get(&host_index)?
                    .get(joint_name)?;
                GlobalTransform::from_matrix(host_world.matrix() * joint_world)
            }
        };
        Some(GlobalTransform::from_matrix(
            base.matrix() * slot.transform.to_matrix(),
        ))
    }
}

/// Recomputes hierarchy and attachment world transforms for this frame.
///
/// The pass runs after gameplay, physics, animation, and IK update the inputs
/// and before rendering or other consumers read world transforms. It:
///
/// - cleans dead parent links and attachments whose target entity was
///   despawned;
/// - resolves scene parents and attachment links in dependency order, with
///   cycle protection when links were inserted outside the helper APIs;
/// - stores each participating entity's [`GlobalTransform`] and writes the
///   decomposed world pose back to [`Position`] and [`Rotation`];
/// - marks model and camera realizations dirty when a computed world transform
///   changes.
///
/// Returns `true` when any world transform changed.
pub fn propagate_transforms(world: &mut World) -> bool {
    clean_hierarchy(world);

    let snapshot = collect_snapshot(world);

    if !snapshot.stale_attachments.is_empty() {
        for entity in &snapshot.stale_attachments {
            let _ = world.detach_component::<Attachment>(entity);
        }
        return propagate_transforms(world);
    }

    let mut participating: HashSet<usize> = HashSet::new();
    participating.extend(snapshot.locals.keys().copied());
    participating.extend(snapshot.parents.keys().copied());
    participating.extend(snapshot.attachments.keys().copied());
    participating.extend(snapshot.children_entities.iter().copied());
    participating.extend(snapshot.previous_globals.keys().copied());
    // Attachment targets need a world transform even if they have no other
    // hierarchy component, so slots are resolved against a stable frame.
    for attachment in snapshot.attachments.values() {
        participating.insert(attachment.target.index);
    }

    let mut resolver = Resolver::new(&snapshot);
    let results: Vec<(usize, GlobalTransform)> = participating
        .iter()
        .map(|&index| (index, resolver.resolve(index)))
        .collect();

    let mut any_changed = false;
    let mut model_changed = Vec::new();
    let mut camera_changed = Vec::new();

    for (index, global) in results {
        let Some(entity) = snapshot.alive.get(&index).copied() else {
            continue;
        };
        let previous = snapshot.previous_globals.get(&index).copied();
        let changed = previous != Some(global);
        if changed {
            any_changed = true;
        }

        let decomposed = global.decompose();
        let _ = world.attach_component(&entity, global);
        let _ = world.attach_component(
            &entity,
            Position(Point3::new(
                decomposed.position.x,
                decomposed.position.y,
                decomposed.position.z,
            )),
        );
        let _ = world.attach_component(&entity, Rotation(decomposed.rotation));

        if changed {
            if has_model_components(world, index) {
                model_changed.push(entity);
            }
            if has_camera_component(world, index) {
                camera_changed.push(entity);
            }
        }
    }

    for entity in model_changed {
        let _ = world.attach_component(&entity, ModelDirty(true));
    }
    for entity in camera_changed {
        let _ = world.attach_component(&entity, CameraDirty(true));
    }

    any_changed
}

fn has_model_components(world: &World, index: usize) -> bool {
    world
        .get_component_store::<ModelDescriptor>()
        .is_some_and(|store| store.get_component(index).is_some())
        || world
            .get_component_store::<ModelInstances>()
            .is_some_and(|store| store.get_component(index).is_some())
}

fn has_camera_component(world: &World, index: usize) -> bool {
    world
        .get_component_store::<CameraDescriptor>()
        .is_some_and(|store| store.get_component(index).is_some())
}

/// Resolves a named slot on `host` to its world-space transform.
///
/// Uses the last propagated [`GlobalTransform`] (falling back to the legacy
/// [`Position`]/[`Rotation`] world cache) and, for joint anchors, the skeleton
/// pose evaluated by the animation pass.
pub fn slot_world_transform(
    world: &World,
    host: &Entity,
    slot_name: &str,
) -> Option<GlobalTransform> {
    if !world.is_valid(host) {
        return None;
    }
    let slots = world.get_component_store::<Slots>()?;
    let slots = slots.get_component(host.index)?;
    let slot = slots.get(slot_name)?;

    let host_node_world = node_global_transform(world, host);
    let host_world = if let Some(instance) = model_instance_transform(world, host) {
        host_node_world.mul_transform(&instance)
    } else {
        host_node_world
    };

    let base = match &slot.anchor {
        SlotAnchor::Host => host_world,
        SlotAnchor::Joint(joint_name) => {
            let joints = world.get_component_store::<SkeletonComponent>()?;
            let skeleton = joints.get_component(host.index)?;
            let joint = skeleton
                .0
                .joints()
                .iter()
                .find(|joint| joint.name == *joint_name)?;
            GlobalTransform::from_matrix(host_world.matrix() * joint.world)
        }
    };

    Some(GlobalTransform::from_matrix(
        base.matrix() * slot.transform.to_matrix(),
    ))
}

/// Returns whether `entity`'s transform depends on `ancestor` through scene
/// parents or attachments.
pub fn transform_depends_on(world: &World, entity: &Entity, ancestor: &Entity) -> bool {
    let mut current = *entity;
    let mut visited = HashSet::new();
    while visited.insert(current.index) {
        if current == *ancestor {
            return true;
        }
        let parent = world
            .get_component_store::<Parent>()
            .and_then(|store| store.get_component(current.index).copied());
        if let Some(parent) = parent {
            current = parent.0;
            continue;
        }
        let attachment = world
            .get_component_store::<Attachment>()
            .and_then(|store| store.get_component(current.index).cloned());
        if let Some(attachment) = attachment {
            current = attachment.target;
            continue;
        }
        break;
    }
    false
}

/// Parents `child` under `parent` while preserving the child's world
/// transform.
///
/// Any active [`Attachment`] on the child is removed because a scene parent
/// becomes its single transform authority. Any existing parent relationship
/// is replaced. Returns an error for invalid entities, cycles, or a parent
/// whose transform cannot be inverted.
pub fn set_parent_keep_world(
    world: &mut World,
    parent: &Entity,
    child: &Entity,
) -> Result<(), ignit_ecs::ECSError> {
    if !world.is_valid(parent) {
        return Err(ignit_ecs::ECSError::InvalidEntity(*parent));
    }
    if !world.is_valid(child) {
        return Err(ignit_ecs::ECSError::InvalidEntity(*child));
    }
    if would_create_cycle(world, parent, child) {
        return Err(ignit_ecs::ECSError::HierarchyCycle);
    }

    let child_world = node_global_transform(world, child);
    let parent_world = node_global_transform(world, parent);
    let Some(inverse_parent) = parent_world.inverse() else {
        return Err(ignit_ecs::ECSError::HierarchyCycle);
    };
    let local = Transform::from_matrix(inverse_parent.matrix() * child_world.matrix());

    let _ = world.detach_component::<Attachment>(child);
    add_child(world, parent, child)?;
    world.attach_component(child, LocalTransform(local))
}

/// Detaches `child` from its scene parent while preserving its world
/// transform.
///
/// The world pose is stored as a root [`LocalTransform`], so the child remains
/// at the same place until it is animated or parented again.
pub fn clear_parent_keep_world(world: &mut World, child: &Entity) -> Option<Entity> {
    if !world.is_valid(child) {
        return None;
    }
    let world_pose = node_global_transform(world, child);
    let previous = detach_from_parent(world, child);
    if let Some(parent) = previous
        && world.is_valid(&parent)
        && let Some(inverse_parent) = node_global_transform(world, &parent).inverse()
    {
        let local = Transform::from_matrix(inverse_parent.matrix() * world_pose.matrix());
        let _ = world.attach_component(child, LocalTransform(local));
        return Some(parent);
    }
    let _ = world.attach_component(child, LocalTransform(world_pose.decompose()));
    previous
}

/// Attaches `follower` to a named slot on `target`, replacing any previous
/// attachment or scene parent.
///
/// The follower keeps its own scene children and slots. It may not attach to
/// itself, and the link is rejected when it would create a dependency cycle
/// through the target's existing parent/attachment chain.
pub fn attach_to_slot(
    world: &mut World,
    follower: &Entity,
    target: &Entity,
    slot: impl Into<String>,
    local: Transform,
    inheritance: TransformInheritance,
) -> Result<(), ignit_ecs::ECSError> {
    if !world.is_valid(follower) {
        return Err(ignit_ecs::ECSError::InvalidEntity(*follower));
    }
    if !world.is_valid(target) {
        return Err(ignit_ecs::ECSError::InvalidEntity(*target));
    }
    if follower == target || transform_depends_on(world, target, follower) {
        return Err(ignit_ecs::ECSError::HierarchyCycle);
    }

    detach_from_parent(world, follower);
    world.attach_component(
        follower,
        Attachment {
            target: *target,
            slot: slot.into(),
            local,
            inheritance,
        },
    )
}

/// Removes an attachment while preserving the follower's world transform.
///
/// If the follower is also parented in the scene tree, the preserved pose is
/// converted into the parent's local space.
pub fn detach_attachment_keep_world(world: &mut World, follower: &Entity) -> bool {
    if !world.is_valid(follower) {
        return false;
    }
    let attachment = world
        .get_component_store::<Attachment>()
        .and_then(|store| store.get_component(follower.index).cloned());
    if attachment.is_none() {
        return false;
    }

    let world_pose = node_global_transform(world, follower);
    let _ = world.detach_component::<Attachment>(follower);

    let local = world
        .get_component_store::<Parent>()
        .and_then(|store| store.get_component(follower.index).copied())
        .filter(|parent| world.is_valid(&parent.0))
        .and_then(|parent| {
            node_global_transform(world, &parent.0)
                .inverse()
                .map(|inverse| Transform::from_matrix(inverse.matrix() * world_pose.matrix()))
        })
        .unwrap_or_else(|| world_pose.decompose());
    let _ = world.attach_component(follower, LocalTransform(local));
    true
}

/// Returns the direct scene ancestors of an entity, from parent to root.
pub fn scene_ancestors(world: &World, entity: &Entity) -> Vec<Entity> {
    ancestors(world, entity)
}

/// Returns every scene descendant of an entity in breadth-first order.
pub fn scene_descendants(world: &World, entity: &Entity) -> Vec<Entity> {
    descendants(world, entity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{Rad, Rotation3};

    fn assert_point(actual: Vector3<f32>, expected: Vector3<f32>) {
        assert!(
            (actual - expected).magnitude() < 1e-4,
            "expected {expected:?}, got {actual:?}"
        );
    }

    fn translation(position: Vector3<f32>) -> Transform {
        Transform::new(
            position,
            Quaternion::new(1.0, 0.0, 0.0, 0.0),
            Vector3::new(1.0, 1.0, 1.0),
        )
    }

    #[test]
    fn child_follows_parent_translation_and_rotation() {
        let mut world = World::new();
        let parent = world.spawn_bundle((
            LocalTransform(Transform::new(
                Vector3::new(10.0, 0.0, 0.0),
                Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2)),
                Vector3::new(1.0, 1.0, 1.0),
            )),
            Slots::new(),
        ));
        let child = world.spawn_entity();
        world
            .attach_component(
                &child,
                LocalTransform(translation(Vector3::new(1.0, 0.0, 0.0))),
            )
            .unwrap();
        ignit_ecs::hierarchy::add_child(&mut world, &parent, &child).unwrap();

        assert!(propagate_transforms(&mut world));

        let global = world
            .get_component_store::<GlobalTransform>()
            .unwrap()
            .get_component(child.index)
            .copied()
            .unwrap();
        let expected =
            Quaternion::from_axis_angle(Vector3::unit_y(), Rad(std::f32::consts::FRAC_PI_2))
                * Vector3::new(1.0, 0.0, 0.0);
        assert_point(
            Vector3::new(
                global.position().x,
                global.position().y,
                global.position().z,
            ),
            Vector3::new(10.0, 0.0, 0.0) + expected,
        );
        let position = world
            .get_component_store::<Position>()
            .unwrap()
            .get_component(child.index)
            .copied()
            .unwrap();
        assert!((position.0.x - 10.0).abs() < 1e-4);
        assert!((position.0.z + 1.0).abs() < 1e-4);
    }

    #[test]
    fn reparent_keeps_world_pose() {
        let mut world = World::new();
        let first = world.spawn_bundle((LocalTransform(translation(Vector3::new(5.0, 0.0, 0.0))),));
        let second =
            world.spawn_bundle((LocalTransform(translation(Vector3::new(-2.0, 3.0, 0.0))),));
        let child = world.spawn_bundle((LocalTransform(translation(Vector3::new(1.0, 2.0, 4.0))),));
        set_parent_keep_world(&mut world, &first, &child).unwrap();
        propagate_transforms(&mut world);
        let world_before = world_transform(&world, &child);

        set_parent_keep_world(&mut world, &second, &child).unwrap();
        propagate_transforms(&mut world);
        let world_after = world_transform(&world, &child);

        assert_point(world_before.position, world_after.position);
    }

    #[test]
    fn entity_can_own_multiple_slots_and_multiple_followers() {
        let mut world = World::new();
        let horse = world.spawn_bundle((
            LocalTransform(translation(Vector3::new(0.0, 1.0, 0.0))),
            Slots::new(),
        ));
        let mut slots = Slots::new();
        slots.insert(
            "saddle.front",
            Slot::host(translation(Vector3::new(0.5, 0.0, 0.0))),
        );
        slots.insert(
            "saddle.back",
            Slot::host(translation(Vector3::new(-0.5, 0.0, 0.0))),
        );
        world.attach_component(&horse, slots).unwrap();

        let rider_a = world.spawn_entity();
        let rider_b = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &rider_a,
            &horse,
            "saddle.front",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();
        attach_to_slot(
            &mut world,
            &rider_b,
            &horse,
            "saddle.back",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();

        propagate_transforms(&mut world);
        let (Some(a), Some(b)) = (
            slot_world_transform(&world, &horse, "saddle.front"),
            slot_world_transform(&world, &horse, "saddle.back"),
        ) else {
            panic!("slots should resolve");
        };
        assert_point(
            Vector3::new(a.position().x, a.position().y, a.position().z),
            Vector3::new(0.5, 1.0, 0.0),
        );
        assert_point(
            Vector3::new(b.position().x, b.position().y, b.position().z),
            Vector3::new(-0.5, 1.0, 0.0),
        );
    }

    #[test]
    fn attachment_chains_resolve_in_order() {
        let mut world = World::new();
        let horse = world.spawn_bundle((
            LocalTransform(translation(Vector3::new(0.0, 1.0, 0.0))),
            Slots::new(),
        ));
        let mut horse_slots = Slots::new();
        horse_slots.insert(
            "saddle",
            Slot::host(translation(Vector3::new(0.5, 0.0, 0.0))),
        );
        world.attach_component(&horse, horse_slots).unwrap();

        let rider = world.spawn_bundle((
            LocalTransform(translation(Vector3::new(100.0, 100.0, 100.0))),
            Slots::new(),
        ));
        let mut rider_slots = Slots::new();
        rider_slots.insert(
            "hand.right",
            Slot::host(translation(Vector3::new(0.25, 0.5, 0.0))),
        );
        world.attach_component(&rider, rider_slots).unwrap();
        attach_to_slot(
            &mut world,
            &rider,
            &horse,
            "saddle",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();

        let weapon = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &weapon,
            &rider,
            "hand.right",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();

        propagate_transforms(&mut world);
        let weapon_pos = world_transform(&world, &weapon).position;
        assert_point(weapon_pos, Vector3::new(0.75, 1.5, 0.0));
    }

    #[test]
    fn attachment_cycles_are_rejected() {
        let mut world = World::new();
        let a = world.spawn_entity();
        let b = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &a,
            &b,
            "slot",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();
        let result = attach_to_slot(
            &mut world,
            &b,
            &a,
            "slot",
            Transform::identity(),
            TransformInheritance::FULL,
        );
        assert!(matches!(result, Err(ignit_ecs::ECSError::HierarchyCycle)));
    }

    #[test]
    fn detaching_preserves_world_pose() {
        let mut world = World::new();
        let target =
            world.spawn_bundle((LocalTransform(translation(Vector3::new(3.0, 0.0, 0.0))),));
        let follower = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &follower,
            &target,
            "missing",
            translation(Vector3::new(1.0, 0.0, 0.0)),
            TransformInheritance::FULL,
        )
        .unwrap();
        // Missing slot falls back to local pose.
        propagate_transforms(&mut world);
        let before = world_transform(&world, &follower);
        assert!(detach_attachment_keep_world(&mut world, &follower));
        propagate_transforms(&mut world);
        let after = world_transform(&world, &follower);
        assert_point(before.position, after.position);
    }

    #[test]
    fn multiple_attachments_can_share_one_slot() {
        let mut world = World::new();
        let target = world.spawn_bundle((
            LocalTransform(translation(Vector3::new(2.0, 0.0, 0.0))),
            Slots::new(),
        ));
        let mut slots = Slots::new();
        slots.insert("seat", Slot::host(Transform::identity()));
        world.attach_component(&target, slots).unwrap();

        let first = world.spawn_entity();
        let second = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &first,
            &target,
            "seat",
            translation(Vector3::new(0.0, 1.0, 0.0)),
            TransformInheritance::FULL,
        )
        .unwrap();
        attach_to_slot(
            &mut world,
            &second,
            &target,
            "seat",
            translation(Vector3::new(0.0, 2.0, 0.0)),
            TransformInheritance::FULL,
        )
        .unwrap();

        propagate_transforms(&mut world);
        assert_point(
            world_transform(&world, &first).position,
            Vector3::new(2.0, 1.0, 0.0),
        );
        assert_point(
            world_transform(&world, &second).position,
            Vector3::new(2.0, 2.0, 0.0),
        );
    }

    #[test]
    fn joint_slot_follows_skeleton_pose() {
        let mut world = World::new();
        let joint = ignit_animation::JointDescriptor {
            node_index: 0,
            name: "hand.right".to_string(),
            parent: None,
            rest: translation(Vector3::new(1.0, 2.0, 0.0)),
        };
        let skeleton =
            ignit_animation::Skeleton::from_descriptor(&ignit_animation::SkeletonDescriptor {
                joints: vec![joint],
                inverse_bind_matrices: vec![Matrix4::from_scale(1.0)],
            });
        let mut slots = Slots::new();
        slots.insert(
            "grip",
            Slot::joint(translation(Vector3::new(0.0, 0.5, 0.0)), "hand.right"),
        );
        let host = world.spawn_bundle((
            LocalTransform(translation(Vector3::new(10.0, 0.0, 0.0))),
            SkeletonComponent(skeleton),
            slots,
        ));
        let weapon = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &weapon,
            &host,
            "grip",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();

        propagate_transforms(&mut world);
        assert_point(
            world_transform(&world, &weapon).position,
            Vector3::new(11.0, 2.5, 0.0),
        );
    }

    #[test]
    fn dead_attachment_targets_are_removed() {
        let mut world = World::new();
        let target = world.spawn_entity();
        let follower = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &follower,
            &target,
            "slot",
            Transform::identity(),
            TransformInheritance::FULL,
        )
        .unwrap();
        world.despawn_entity(&target);

        propagate_transforms(&mut world);
        let attachment = world
            .get_component_store::<Attachment>()
            .and_then(|store| store.get_component(follower.index).cloned());
        assert!(attachment.is_none());
    }

    #[test]
    fn scale_inheritance_mask_can_exclude_scale() {
        let mut world = World::new();
        let target = world.spawn_bundle((
            LocalTransform(Transform::new(
                Vector3::new(0.0, 0.0, 0.0),
                Quaternion::new(1.0, 0.0, 0.0, 0.0),
                Vector3::new(2.0, 2.0, 2.0),
            )),
            Slots::new(),
        ));
        let mut slots = Slots::new();
        slots.insert("socket", Slot::host(Transform::identity()));
        world.attach_component(&target, slots).unwrap();
        let follower = world.spawn_entity();
        attach_to_slot(
            &mut world,
            &follower,
            &target,
            "socket",
            Transform::identity(),
            TransformInheritance::FULL.with_scale(false),
        )
        .unwrap();
        propagate_transforms(&mut world);
        let scale = world_transform(&world, &follower).scale;
        assert!((scale.x - 1.0).abs() < 1e-4);
    }
}
