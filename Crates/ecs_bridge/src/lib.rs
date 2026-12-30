//! # Ignit ECS Bridge
//!
//! Bridge types that connect the ECS library (`ignit_ecs`) with engine-specific
//! state — frame timing, input, window, and GPU resources. These types are
//! designed to be inserted into `ignit_ecs::World` as **resources** via
//! `world.insert_resource(...)`, making them accessible to ECS systems through
//! `Res<T>` / `ResMut<T>` parameters, while entity-facing state is attached as
//! **components**.
//!
//! This crate exists to keep `ignit_ecs` engine-agnostic while providing the
//! glue layer that Ignit's runtime, renderer, and game code depend on.
//!
//! ## Components
//!
//! Gameplay and scene entities describe *what* they are through descriptors
//! and *where* they are through transforms:
//!
//! - [`Position`] and [`Rotation`] hold the world-space transform shared by
//!   cameras, models, lights, and 2D or 3D gameplay entities.
//! - [`LocalTransform`] and [`GlobalTransform`] describe transform-hierarchy
//!   nodes. [`Slots`] defines named frames owned by an entity (optionally
//!   anchored to a skeleton joint), and [`Attachment`] makes an entity follow
//!   another entity's slot at runtime. [`propagate_transforms`] resolves both
//!   relationships and updates `Position`/`Rotation` as the world-space cache.
//! - [`CameraDescriptor`] holds projection properties; [`CameraDirty`] marks
//!   changes and [`CameraRealization`] marks an entity whose camera has been
//!   uploaded to the GPU. [`ActiveCamera`] selects the rendered camera, and
//!   [`EditorCamera`] opts a camera out of gameplay controls.
//! - [`ModelDescriptor`] and [`ModelInstances`] describe a mesh, its materials,
//!   and one or more instance transforms. [`ModelInstanceSelector3D`] chooses
//!   which instance a 3D physics body drives. [`ModelDirty`] marks changes and
//!   [`ModelRealization`] holds the shared GPU model state.
//! - [`LightDescriptor`] holds light type, color, direction, and range;
//!   [`LightDirty`] and [`ShadowDirtyFlag`] mark changes, [`LightSlotIndex`]
//!   records the stable GPU storage-buffer slot, and [`PrevPosition`] caches
//!   the previous position for movement detection.
//! - [`AnimationPlayer`], [`AnimationClips`], [`SkeletonComponent`], and
//!   [`SkinComponent`] drive CPU or compute skinning of imported models.
//! - 2D entities use [`Shape2D`] with [`Transform2D`],
//!   [`Camera2DComponent`], and [`ActiveCamera2D`]. The [`scene_2d`] module
//!   converts these components to and from serializable 2D scene documents.
//!
//! The [`fields`] and [`editable`] modules expose editing metadata so the debug
//! UI can edit component values and fields generically.
//!
//! ## Resources
//!
//! Resources fall into several groups, all defined in [`resources`]:
//!
//! - **Time and performance**: [`FrameCounter`], [`DeltaTime`], [`TotalTime`],
//!   [`FpsStats`], [`FrameTimings`], [`TimingsHistoryConfig`], and
//!   [`PerformanceLogConfig`].
//! - **Input and window**: [`InputSnapshot`], [`CursorPosition`],
//!   [`CursorWorld2D`], [`WindowSize`], [`WindowEventQueue`],
//!   [`WindowScaleFactor`], [`InputCapture`], [`InputModifiers`],
//!   [`UiGamepadInput`], [`CursorGrabConfig`], and [`CursorGrabState`].
//! - **GPU state**: [`DeviceResource`], [`QueueResource`],
//!   [`AdapterResource`], [`SurfaceFormatResource`], and
//!   [`SceneColorFormatResource`]. Shared caches include [`MeshCacheResource`],
//!   [`MaterialCacheResource`], and [`PipelineCacheResource`].
//! - **Scene realization state**: [`CameraStore`] maps entity indices to GPU
//!   cameras; [`LightBufferResource`], [`LightSlotTracker`], and [`ShadowMapCache`]
//!   track the packed light buffer and shadow slots;
//!   [`EnvironmentDescriptorResource`], [`EnvironmentDescriptorLast`],
//!   [`EnvironmentGpuResource`], [`IblBrdfResource`], [`CullResource`], and
//!   [`FrozenFrustum`] hold environment, IBL, and culling state.
//! - **Importer state**: [`ImportQueueResource`] queues glTF tasks,
//!   [`ImportResultsResource`] buffers completed results, and
//!   [`ImporterResource`] owns the background importer.
//! - **Presentation and scheduling**: [`SceneViewport`],
//!   [`ScenePresentationMode`], [`SceneTargetSurface`], [`DebugViewAtlas`],
//!   [`EngineEvents`], [`VolumetricSettings`], [`PlanarReflectionSettings`],
//!   [`SkyClock`], and [`CloudSettings`].
//!
//! ## Realization pipeline
//!
//! The runtime writes frame resources before schedules run and drives
//! realization after gameplay systems finish:
//!
//! 1. Gameplay or import systems attach descriptors (`CameraDescriptor`,
//!    `ModelDescriptor`, `LightDescriptor`, …) with [`Position`] and
//!    [`Rotation`], and mark them with the corresponding `*Dirty` component.
//!    Imported assets flow through [`ImportQueueResource`] into
//!    [`ImporterResource`], whose completed results let the importer system
//!    spawn entities.
//! 2. The camera realization system consults [`DeviceResource`] and
//!    [`QueueResource`], builds or updates the camera in [`CameraStore`], and
//!    attaches [`CameraRealization`] while clearing [`CameraDirty`].
//! 3. Model realization resolves meshes and materials through the shared
//!    caches, produces a [`ModelRealization`] from [`ModelDescriptor`] and
//!    [`ModelInstances`], and clears [`ModelDirty`]. Animation systems then
//!    update [`AnimationPlayer`] and skinning against the realized model.
//! 4. Light realization assigns [`LightSlotIndex`] slots, packs the lights
//!    into [`LightBufferResource`], records shadow-slot assignments in
//!    [`ShadowMapCache`], and uses [`ShadowDirtyFlag`] for incremental shadow
//!    updates.
//! 5. Environment realization consumes [`EnvironmentDescriptorResource`],
//!    applies [`SkyClock`] and [`CloudSettings`], and publishes
//!    [`EnvironmentGpuResource`] and [`EnvironmentDescriptorLast`] for the
//!    renderer.
//! 6. Rendering reads [`ActiveCamera`] (or [`ActiveCamera2D`]),
//!    [`SceneViewport`], [`ScenePresentationMode`], and the realized GPU
//!    resources; systems request window actions by pushing into [`EngineEvents`].
//!
//! ## Example
//!
//! Describing an entity and inserting a timing resource:
//!
//! ```
//! use cgmath::Vector3;
//! use ignit_ecs_bridge::{DeltaTime, LightDescriptor, Position, Rotation};
//! use ignit_ecs::World;
//!
//! let mut world = World::new();
//! world.insert_resource(DeltaTime(1.0 / 60.0));
//!
//! let sun = LightDescriptor::new_directional(
//!     Vector3::new(0.0, -1.0, 0.0),
//!     Vector3::new(1.0, 0.95, 0.8),
//!     3.0,
//! );
//! assert_eq!(sun.kind_label(), "Directional");
//!
//! let pos = Position::new(0.0, 5.0, 0.0);
//! let rot = Rotation::identity();
//! assert_eq!(pos.0.x, 0.0);
//! assert_eq!(rot.forward_right_up().0, Vector3::new(1.0, 0.0, 0.0));
//! ```

extern crate self as ignit_ecs_bridge;

pub mod resources;
pub use resources::*;

pub mod components;
pub use components::*;

pub mod transform;
pub use transform::*;

pub mod scene_2d;
pub use scene_2d::scene_2d_shape_from_runtime;

pub mod editable;
pub mod fields;
pub use editable::*;
pub use fields::*;

/// Derive the per-field editing metadata for a component.
///
/// Named fields whose types implement [`EditableValue`] are included. Mark
/// unsupported fields with `#[editable(skip)]`.
pub use ignit_macros::EditableFields;
