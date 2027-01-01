//! Serializable 2D scene documents.
//!
//! [`Scene2D`] is the 2D payload of the unified scene document format. Its
//! shape descriptions mirror [`ShapeGeometry`], so the
//! authored extents, pivots, colors, draw order, visibility, clipping, camera,
//! and optional physics declarations serialize without depending on the ECS or
//! a physics backend.
//!
//! Conversions are provided for the engine-side types:
//!
//! - [`Scene2DTransform`] converts to and from [`ignit_math::Transform2D`].
//! - [`Scene2DCamera`] converts to and from [`Camera2D`].
//! - [`Scene2DCamera`]`s projection and [`Scene2DShape`] convert to
//!   [`Camera2D`], [`ShapeDescriptor`], [`ShapeGeometry`], and
//!   [`ShapeCollider`].
//! - [`Scene2DCollider`] converts to and from [`ColliderShape`].
//!
//! ECS component conversions live in `ignit_ecs_bridge`, and physics
//! component/module conversions live in `ignit_physics_2d`, keeping Rapier out
//! of this crate.
//!
//! # Example
//!
//! ```
//! use ignit_2d::{Scene2D, Scene2DShape, Scene2DShapeKind, Scene2DTransform};
//!
//! let mut scene = Scene2D::default();
//! scene.shapes.push(Scene2DShape {
//!     shape: Scene2DShapeKind::Circle,
//!     size: [2.0, 2.0],
//!     color: [1.0, 0.0, 0.0, 1.0],
//!     transform: Scene2DTransform::from_translation([1.0, 2.0]),
//!     ..Scene2DShape::default()
//! });
//!
//! let geometry = scene.shapes[0].geometry();
//! assert_eq!(geometry.kind, ignit_2d::ShapeKind::Circle);
//! assert_eq!(geometry.size.x, 2.0);
//! ```

use cgmath::{Point2, Point3, Rad, Vector2};
use serde::{Deserialize, Serialize};

use crate::camera::Camera2D;
use crate::clip::ClipRect;
use crate::shape::{ColliderShape, ShapeCollider, ShapeDescriptor, ShapeGeometry, ShapeKind};
use crate::vertex::Vertex2D;
use ignit_math::Transform2D;

/// Default screen pixels-per-metre value for 2D physics documents.
pub const DEFAULT_SCENE_2D_PIXELS_PER_METER: f32 = 100.0;

/// Default fixed simulation rate for 2D physics documents.
pub const DEFAULT_SCENE_2D_RATE_HZ: f32 = 60.0;

/// A serializable 2D scene: shapes, an optional camera, and optional physics
/// settings.
///
/// `shapes` are stored in authoring order. Rendering also sorts by each
/// shape's `z`, so vector order and `z` are both preserved.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2D {
    /// Transform groups that can parent shapes and other groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Scene2DGroup>,
    /// Parent relationships between groups and shapes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<Scene2DParent>,
    /// Shapes in authoring/document order.
    pub shapes: Vec<Scene2DShape>,
    /// Optional 2D camera.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<Scene2DCamera>,
    /// Optional 2D physics world settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics: Option<Scene2DPhysicsSettings>,
    /// Optional linear RGBA clear/background color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<[f32; 4]>,
}

impl Scene2D {
    /// Creates an empty 2D scene with no shapes, camera, physics, or
    /// background.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a transform group to the scene.
    pub fn add_group(&mut self, group: Scene2DGroup) -> &mut Self {
        self.groups.push(group);
        self
    }

    /// Returns whether a group or shape with `id` exists.
    pub fn node_exists(&self, id: &str) -> bool {
        self.groups
            .iter()
            .any(|group| group.id.as_deref() == Some(id))
            || self
                .shapes
                .iter()
                .any(|shape| shape.id.as_deref() == Some(id))
    }

    /// Returns the parent ID of a group or shape, if it has one.
    pub fn parent_of(&self, child: &str) -> Option<&str> {
        self.parents
            .iter()
            .find(|parent| parent.child == child)
            .map(|parent| parent.parent.as_str())
    }

    /// Returns the IDs of direct children of `parent`.
    pub fn children_of(&self, parent: &str) -> Vec<&str> {
        self.parents
            .iter()
            .filter(|relationship| relationship.parent == parent)
            .map(|relationship| relationship.child.as_str())
            .collect()
    }

    /// Sets or clears the parent of `child`.
    ///
    /// Rejects unknown nodes, self-parenting, and cycles.
    pub fn set_parent(
        &mut self,
        child: impl Into<String>,
        parent: Option<impl Into<String>>,
    ) -> Result<(), String> {
        let child = child.into();
        if !self.node_exists(&child) {
            return Err(format!("2D scene node '{child}' does not exist"));
        }
        let Some(parent) = parent else {
            self.parents
                .retain(|relationship| relationship.child != child);
            return Ok(());
        };
        let parent = parent.into();
        if !self
            .groups
            .iter()
            .any(|group| group.id.as_deref() == Some(parent.as_str()))
        {
            return Err(format!("2D scene parent '{parent}' is not a group"));
        }
        if child == parent {
            return Err(format!("2D scene node '{child}' cannot parent itself"));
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
        self.parents
            .retain(|relationship| relationship.child != child);
        self.parents.push(Scene2DParent { child, parent });
        Ok(())
    }

    /// Returns the stored local transform of a group or shape.
    pub fn local_transform(&self, id: &str) -> Option<Scene2DTransform> {
        if let Some(group) = self
            .groups
            .iter()
            .find(|group| group.id.as_deref() == Some(id))
        {
            return Some(group.transform);
        }
        self.shapes
            .iter()
            .find(|shape| shape.id.as_deref() == Some(id))
            .map(|shape| shape.transform)
    }

    /// Composes a local transform with its parent chain, stopping at invalid
    /// links so previews remain stable while diagnostics report the problem.
    pub fn compose_parent_world(
        &self,
        id: Option<&str>,
        local: &Scene2DTransform,
    ) -> Scene2DTransform {
        let Some(id) = id else {
            return *local;
        };
        let mut chain = Vec::new();
        let mut visited = std::collections::HashSet::new();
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
        let mut world = *local;
        for parent in chain.iter().rev() {
            world = compose_transforms(parent, &world);
        }
        world
    }

    /// Returns the resolved world transform of a group or shape.
    pub fn world_transform(&self, id: &str) -> Option<Scene2DTransform> {
        let local = self.local_transform(id)?;
        Some(self.compose_parent_world(Some(id), &local))
    }

    /// Returns a shape's world transform including its parent chain.
    pub fn shape_world_transform(&self, shape: &Scene2DShape) -> Scene2DTransform {
        self.compose_parent_world(shape.id.as_deref(), &shape.transform)
    }

    /// Converts a world-space point into the local placement of `child`,
    /// accounting for its parent group chain.
    pub fn local_position_for_world_point(&self, child: &str, world: [f32; 2]) -> [f32; 2] {
        let Some(parent) = self.parent_of(child) else {
            return world;
        };
        let Some(parent_world) = self.world_transform(parent) else {
            return world;
        };
        inverse_transform_point(&parent_world, world)
    }

    /// Validates parent references and cycles.
    pub fn validate_hierarchy(&self) -> Result<(), String> {
        for group in &self.groups {
            if group.id.as_deref().is_none_or(|id| id.trim().is_empty()) {
                return Err("2D scene group is missing an ID".to_string());
            }
        }
        let mut seen = std::collections::HashSet::new();
        for relationship in &self.parents {
            if !self.node_exists(&relationship.child) {
                return Err(format!(
                    "2D scene parent references unknown child '{}'",
                    relationship.child
                ));
            }
            if !self.node_exists(&relationship.parent) {
                return Err(format!(
                    "2D scene parent references unknown parent '{}'",
                    relationship.parent
                ));
            }
            if !self
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(relationship.parent.as_str()))
            {
                return Err(format!(
                    "2D scene parent '{}' is not a group",
                    relationship.parent
                ));
            }
            if !seen.insert(relationship.child.as_str()) {
                return Err(format!(
                    "2D scene node '{}' has more than one parent",
                    relationship.child
                ));
            }
            let mut current = self.parent_of(&relationship.child).map(str::to_string);
            let mut visited = std::collections::HashSet::new();
            while let Some(node) = current {
                if !visited.insert(node.clone()) {
                    return Err(format!("2D scene hierarchy contains a cycle at '{node}'"));
                }
                current = self.parent_of(&node).map(str::to_string);
            }
        }
        Ok(())
    }

    /// Finds a shape by its stable document ID.
    pub fn shape(&self, id: &str) -> Option<&Scene2DShape> {
        self.shapes
            .iter()
            .find(|shape| shape.id.as_deref() == Some(id))
    }

    /// Finds a shape mutably by its stable document ID.
    pub fn shape_mut(&mut self, id: &str) -> Option<&mut Scene2DShape> {
        self.shapes
            .iter_mut()
            .find(|shape| shape.id.as_deref() == Some(id))
    }

    /// Finds a shape's index by its stable document ID.
    pub fn shape_index(&self, id: &str) -> Option<usize> {
        self.shapes
            .iter()
            .position(|shape| shape.id.as_deref() == Some(id))
    }

    /// Validates shape identity metadata.
    ///
    /// Missing IDs are allowed here because editors assign them on first save;
    /// an explicitly empty ID and duplicate IDs are rejected.
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        for (index, shape) in self.shapes.iter().enumerate() {
            if let Some(id) = &shape.id {
                if id.trim().is_empty() {
                    return Err(format!("2D shape {index} has an empty ID"));
                }
                if !ids.insert(id.clone()) {
                    return Err(format!("duplicate 2D shape ID '{id}'"));
                }
            }
        }
        for (index, group) in self.groups.iter().enumerate() {
            if let Some(id) = &group.id {
                if id.trim().is_empty() {
                    return Err(format!("2D group {index} has an empty ID"));
                }
                if !ids.insert(id.clone()) {
                    return Err(format!("duplicate 2D scene ID '{id}'"));
                }
            }
        }
        self.validate_hierarchy()
    }

    /// Converts the authored camera into a runtime [`Camera2D`], if present.
    pub fn camera_2d(&self) -> Option<Camera2D> {
        self.camera.as_ref().map(Camera2D::from)
    }
}

/// One named transform group in a 2D scene document.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DGroup {
    /// Stable editor identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name shown in editor outliners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Local transform relative to the group's parent, or world when unparented.
    pub transform: Scene2DTransform,
}

/// Parent relationship between two 2D scene nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene2DParent {
    /// ID of the child group or shape.
    pub child: String,
    /// ID of the parent group.
    pub parent: String,
}

/// Composes a parent transform with a child local transform.
pub fn compose_transforms(parent: &Scene2DTransform, child: &Scene2DTransform) -> Scene2DTransform {
    let parent_transform: Transform2D = (*parent).into();
    let child_transform: Transform2D = (*child).into();
    let position = parent_transform.transform_point(child_transform.position);
    Scene2DTransform {
        position: [position.x, position.y],
        rotation: parent_transform.rotation + child_transform.rotation,
        scale: [
            parent_transform.scale.x * child_transform.scale.x,
            parent_transform.scale.y * child_transform.scale.y,
        ],
    }
}

/// Inverse-maps a world point through a 2D TRS transform.
pub fn inverse_transform_point(transform: &Scene2DTransform, world: [f32; 2]) -> [f32; 2] {
    let dx = world[0] - transform.position[0];
    let dy = world[1] - transform.position[1];
    let (sin, cos) = transform.rotation.sin_cos();
    let x = dx * cos + dy * sin;
    let y = -dx * sin + dy * cos;
    let scale_x = if transform.scale[0].abs() < f32::EPSILON {
        1.0
    } else {
        transform.scale[0]
    };
    let scale_y = if transform.scale[1].abs() < f32::EPSILON {
        1.0
    } else {
        transform.scale[1]
    };
    [x / scale_x, y / scale_y]
}

/// Converts a world-space TRS transform into the local transform under
/// `parent`. Non-uniform parent scale with a rotated child cannot represent
/// shear exactly and is approximated component-wise.
pub fn local_transform_from_world(
    parent: &Scene2DTransform,
    world: &Scene2DTransform,
) -> Scene2DTransform {
    let position = inverse_transform_point(parent, world.position);
    let scale_x = if parent.scale[0].abs() < f32::EPSILON {
        1.0
    } else {
        parent.scale[0]
    };
    let scale_y = if parent.scale[1].abs() < f32::EPSILON {
        1.0
    } else {
        parent.scale[1]
    };
    Scene2DTransform {
        position,
        rotation: world.rotation - parent.rotation,
        scale: [world.scale[0] / scale_x, world.scale[1] / scale_y],
    }
}

/// One serializable 2D shape entity.
///
/// `size` is the shape's full local extent in world units and `pivot` is the
/// normalized pivot inside those bounds (`(0.5, 0.5)` is the center). These
/// match [`ignit_ecs_bridge::Shape2D`] semantics: geometry is centered on the
/// local origin and the pivot offset moves it so `transform.position` places
/// the pivot point.
///
/// [`ignit_ecs_bridge::Shape2D`]: https://docs.rs/ignit_ecs_bridge
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DShape {
    /// Stable editor identity. Assigned on first editor save when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Optional display name shown in editor outliners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Geometry family.
    pub shape: Scene2DShapeKind,
    /// Full local extent `(width, height)` in world units.
    pub size: [f32; 2],
    /// Scene-space placement of this shape's pivot.
    pub transform: Scene2DTransform,
    /// Linear or sRGB RGBA fill color, matching [`ShapeDescriptor::color`].
    pub color: [f32; 4],
    /// Normalized pivot within the bounds; `(0.5, 0.5)` is the center.
    pub pivot: [f32; 2],
    /// Draw order; lower values render first.
    pub z: f32,
    /// Whether the shape is rendered.
    pub visible: bool,
    /// Optional world-space clip rectangle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<Scene2DClipRect>,
    /// Optional 2D physics declaration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics: Option<Scene2DPhysics>,
}

impl Default for Scene2DShape {
    fn default() -> Self {
        Self {
            id: None,
            label: None,
            shape: Scene2DShapeKind::Rect,
            size: [1.0, 1.0],
            transform: Scene2DTransform::default(),
            color: [1.0, 1.0, 1.0, 1.0],
            pivot: [0.5, 0.5],
            z: 0.0,
            visible: true,
            clip: None,
            physics: None,
        }
    }
}

impl Scene2DShape {
    /// Creates a visible, centered shape with default transform and color.
    pub fn new(shape: Scene2DShapeKind, size: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            shape,
            size,
            color,
            ..Self::default()
        }
    }

    /// Returns the geometry semantics shared with [`ShapeGeometry`].
    pub fn geometry(&self) -> ShapeGeometry {
        ShapeGeometry::new(
            self.shape.shape_kind(),
            Vector2::new(self.size[0], self.size[1]),
        )
    }

    /// Returns the runtime shape descriptor for this shape.
    pub fn descriptor(&self) -> ShapeDescriptor {
        ShapeDescriptor::solid(self.shape.shape_kind(), self.color)
    }

    /// Returns the local-space translation that places the pivot at the local
    /// origin.
    pub fn pivot_offset(&self) -> Vector2<f32> {
        let size = self.geometry().size;
        Vector2::new(
            (0.5 - self.pivot[0]) * size.x,
            (0.5 - self.pivot[1]) * size.y,
        )
    }

    /// Generates local-space vertices, offset so the shape's pivot is at the
    /// local origin.
    pub fn vertices(&self) -> Vec<Vertex2D> {
        let mut vertices = self.geometry().vertices(self.color);
        let offset = self.pivot_offset();
        for vertex in &mut vertices {
            vertex.position[0] += offset.x;
            vertex.position[1] += offset.y;
        }
        vertices
    }

    /// Returns a collider matching the rendered geometry, including the pivot
    /// offset.
    pub fn collider(&self) -> ShapeCollider {
        self.geometry().collider().translated(self.pivot_offset())
    }

    /// Resolves this shape's optional physics declaration into a collider.
    ///
    /// Returns `None` when the shape does not declare physics.
    pub fn physics_collider(&self) -> Option<ShapeCollider> {
        self.physics.as_ref().map(|physics| physics.collider(self))
    }
}

/// 2D shape geometry family matching [`ShapeKind`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scene2DShapeKind {
    /// Axis-aligned rectangle filling `size`.
    #[default]
    Rect,
    /// Isosceles triangle pointing towards +Y, filling `size`.
    Triangle,
    /// Circle (or axis-aligned ellipse) inscribed in `size`.
    Circle,
    /// Regular polygon with `edges` sides (clamped to at least 3).
    Polygon {
        /// Number of polygon edges.
        edges: u32,
    },
}

impl Scene2DShapeKind {
    /// Converts to the runtime [`ShapeKind`].
    pub fn shape_kind(self) -> ShapeKind {
        match self {
            Self::Rect => ShapeKind::Rect,
            Self::Triangle => ShapeKind::Triangle,
            Self::Circle => ShapeKind::Circle,
            Self::Polygon { edges } => ShapeKind::Polygon(edges.max(3)),
        }
    }

    /// Converts from the runtime [`ShapeKind`].
    pub fn from_shape_kind(kind: ShapeKind) -> Self {
        match kind {
            ShapeKind::Rect => Self::Rect,
            ShapeKind::Triangle => Self::Triangle,
            ShapeKind::Circle => Self::Circle,
            ShapeKind::Polygon(edges) => Self::Polygon { edges },
        }
    }

    /// User-facing kind label used by editor choice properties.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rect",
            Self::Triangle => "Triangle",
            Self::Circle => "Circle",
            Self::Polygon { .. } => "Polygon",
        }
    }
}

/// Serializable 2D transform matching [`ignit_math::Transform2D`].
///
/// The transform is applied in scale, rotation, translation order.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DTransform {
    /// Translation `[x, y]` in world units.
    pub position: [f32; 2],
    /// Counter-clockwise rotation in radians.
    pub rotation: f32,
    /// Per-axis scale `[x, y]`; identity is `[1.0, 1.0]`.
    pub scale: [f32; 2],
}

impl Default for Scene2DTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl Scene2DTransform {
    /// The identity transform.
    pub fn identity() -> Self {
        Self {
            position: [0.0, 0.0],
            rotation: 0.0,
            scale: [1.0, 1.0],
        }
    }

    /// Creates a transform with only a translation.
    pub fn from_translation(position: [f32; 2]) -> Self {
        Self {
            position,
            ..Self::identity()
        }
    }

    /// Creates a transform from translation, rotation in radians, and scale.
    pub fn new(position: [f32; 2], rotation: f32, scale: [f32; 2]) -> Self {
        Self {
            position,
            rotation,
            scale,
        }
    }

    /// Rotation in degrees, for editor property rows.
    pub fn rotation_degrees(&self) -> f32 {
        self.rotation.to_degrees()
    }

    /// Sets rotation from degrees.
    pub fn set_rotation_degrees(&mut self, degrees: f32) {
        self.rotation = degrees.to_radians();
    }
}

impl From<Scene2DTransform> for Transform2D {
    fn from(transform: Scene2DTransform) -> Self {
        Transform2D::new(
            Vector2::new(transform.position[0], transform.position[1]),
            transform.rotation,
            Vector2::new(transform.scale[0], transform.scale[1]),
        )
    }
}

impl From<&Scene2DTransform> for Transform2D {
    fn from(transform: &Scene2DTransform) -> Self {
        (*transform).into()
    }
}

impl From<Transform2D> for Scene2DTransform {
    fn from(transform: Transform2D) -> Self {
        Self {
            position: [transform.position.x, transform.position.y],
            rotation: transform.rotation,
            scale: [transform.scale.x, transform.scale.y],
        }
    }
}

impl From<&Transform2D> for Scene2DTransform {
    fn from(transform: &Transform2D) -> Self {
        (*transform).into()
    }
}

/// Serializable world-space clip rectangle matching [`ClipRect`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Scene2DClipRect {
    /// Lower-left corner in world space.
    pub min: [f32; 2],
    /// Upper-right corner in world space.
    pub max: [f32; 2],
}

impl From<Scene2DClipRect> for ClipRect {
    fn from(clip: Scene2DClipRect) -> Self {
        ClipRect::new(
            Vector2::new(clip.min[0], clip.min[1]),
            Vector2::new(clip.max[0], clip.max[1]),
        )
    }
}

impl From<ClipRect> for Scene2DClipRect {
    fn from(clip: ClipRect) -> Self {
        Self {
            min: [clip.min.x, clip.min.y],
            max: [clip.max.x, clip.max.y],
        }
    }
}

/// 2D camera direction and projection selected by [`Scene2DCamera`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Scene2DCameraProjection {
    /// Standard 2D orthographic projection.
    Orthographic {
        /// Center of the camera view in world space as `[x, y]`.
        eye: [f32; 2],
        /// Pixels per world unit.
        zoom: f32,
        /// Near clip distance in view space.
        near: f32,
        /// Far clip distance in view space.
        far: f32,
    },
    /// Perspective projection for 2.5D or isometric views.
    Perspective {
        /// Camera position in world space as `[x, y, z]`.
        eye: [f32; 3],
        /// Vertical field of view in degrees.
        fov_degrees: f32,
        /// Near clip distance in view space.
        near: f32,
        /// Far clip distance in view space.
        far: f32,
    },
}

impl Default for Scene2DCameraProjection {
    fn default() -> Self {
        Self::Orthographic {
            eye: [0.0, 0.0],
            zoom: 1.0,
            near: 0.0,
            far: 100.0,
        }
    }
}

/// Serializable 2D camera matching [`Camera2D`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DCamera {
    /// Projection mode and its parameters.
    pub projection: Scene2DCameraProjection,
}

impl Scene2DCamera {
    /// Creates an orthographic camera centered at the origin.
    pub fn orthographic(zoom: f32) -> Self {
        Self {
            projection: Scene2DCameraProjection::Orthographic {
                eye: [0.0, 0.0],
                zoom,
                near: 0.0,
                far: 100.0,
            },
        }
    }

    /// Creates an orthographic camera centered at `eye`.
    pub fn orthographic_at(eye: [f32; 2], zoom: f32) -> Self {
        Self {
            projection: Scene2DCameraProjection::Orthographic {
                eye,
                zoom,
                near: 0.0,
                far: 100.0,
            },
        }
    }

    /// Creates a perspective camera.
    pub fn perspective(eye: [f32; 3], fov_degrees: f32, near: f32, far: f32) -> Self {
        Self {
            projection: Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            },
        }
    }

    /// Converts this document camera into a runtime [`Camera2D`].
    pub fn to_camera_2d(&self) -> Camera2D {
        self.into()
    }

    /// Creates a document camera from a runtime [`Camera2D`].
    pub fn from_camera_2d(camera: &Camera2D) -> Self {
        camera.into()
    }
}

impl From<&Scene2DCamera> for Camera2D {
    fn from(camera: &Scene2DCamera) -> Self {
        match &camera.projection {
            Scene2DCameraProjection::Orthographic {
                eye,
                zoom,
                near,
                far,
            } => Camera2D::Orthographic {
                eye: Point2::new(eye[0], eye[1]),
                zoom: *zoom,
                near: *near,
                far: *far,
            },
            Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            } => Camera2D::Perspective {
                eye: Point3::new(eye[0], eye[1], eye[2]),
                fov: Rad(fov_degrees.to_radians()),
                near: *near,
                far: *far,
            },
        }
    }
}

impl From<Scene2DCamera> for Camera2D {
    fn from(camera: Scene2DCamera) -> Self {
        Camera2D::from(&camera)
    }
}

impl From<&Camera2D> for Scene2DCamera {
    fn from(camera: &Camera2D) -> Self {
        match camera {
            Camera2D::Orthographic {
                eye,
                zoom,
                near,
                far,
            } => Self {
                projection: Scene2DCameraProjection::Orthographic {
                    eye: [eye.x, eye.y],
                    zoom: *zoom,
                    near: *near,
                    far: *far,
                },
            },
            Camera2D::Perspective {
                eye,
                fov,
                near,
                far,
            } => Self {
                projection: Scene2DCameraProjection::Perspective {
                    eye: [eye.x, eye.y, eye.z],
                    fov_degrees: fov.0.to_degrees(),
                    near: *near,
                    far: *far,
                },
            },
        }
    }
}

impl From<Camera2D> for Scene2DCamera {
    fn from(camera: Camera2D) -> Self {
        Self::from(&camera)
    }
}

/// 2D physics world settings matching [`ignit_physics_2d::PhysicsModule2D`].
///
/// [`ignit_physics_2d::PhysicsModule2D`]: https://docs.rs/ignit_physics_2d
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DPhysicsSettings {
    /// World gravity in metres per second squared.
    pub gravity: [f32; 2],
    /// Fixed simulation rate in hertz.
    pub rate_hz: f32,
    /// Screen pixels per world metre for games that think in pixels.
    pub pixels_per_meter: f32,
}

impl Default for Scene2DPhysicsSettings {
    fn default() -> Self {
        Self {
            gravity: [0.0, -9.81],
            rate_hz: DEFAULT_SCENE_2D_RATE_HZ,
            pixels_per_meter: DEFAULT_SCENE_2D_PIXELS_PER_METER,
        }
    }
}

/// Body motion kind in a 2D scene physics declaration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scene2DMotion {
    /// Fixed level geometry.
    #[default]
    Static,
    /// Simulated by forces and contacts.
    Dynamic,
    /// Driven by gameplay targets.
    Kinematic,
}

/// Collider shape in a 2D scene physics declaration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Scene2DCollider {
    /// Use the rendered shape's bounds (matching `ShapeGeometry::collider`).
    #[default]
    Auto,
    /// Explicit axis-aligned box half extents in metres.
    Cuboid {
        /// Half extents `[x, y]` in metres.
        half_extents: [f32; 2],
    },
    /// Circle in metres.
    Ball {
        /// Circle radius in metres.
        radius: f32,
    },
    /// Explicit convex polygon in local space, counter-clockwise.
    ConvexPolygon {
        /// Polygon vertices `[x, y]` in metres.
        points: Vec<[f32; 2]>,
    },
}

impl Scene2DCollider {
    /// Converts an explicit collider into a runtime [`ColliderShape`].
    ///
    /// Returns `None` for [`Scene2DCollider::Auto`], which must be resolved
    /// against the owning shape.
    pub fn explicit_collider_shape(&self) -> Option<ColliderShape> {
        match self {
            Self::Auto => None,
            Self::Cuboid { half_extents } => Some(ColliderShape::Cuboid {
                half_extents: Vector2::new(half_extents[0], half_extents[1]),
            }),
            Self::Ball { radius } => Some(ColliderShape::Ball { radius: *radius }),
            Self::ConvexPolygon { points } => Some(ColliderShape::ConvexPolygon {
                points: points
                    .iter()
                    .map(|point| Vector2::new(point[0], point[1]))
                    .collect(),
            }),
        }
    }

    /// Creates a document collider from a runtime [`ColliderShape`].
    pub fn from_collider_shape(shape: &ColliderShape) -> Self {
        match shape {
            ColliderShape::Cuboid { half_extents } => Self::Cuboid {
                half_extents: [half_extents.x, half_extents.y],
            },
            ColliderShape::Ball { radius } => Self::Ball { radius: *radius },
            ColliderShape::ConvexPolygon { points } => Self::ConvexPolygon {
                points: points.iter().map(|point| [point.x, point.y]).collect(),
            },
        }
    }
}

/// Physics declaration attached to one 2D scene shape.
///
/// Defaults produce fixed geometry with an automatic collider derived from the
/// rendered shape, matching the 3D scene physics defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene2DPhysics {
    /// Whether the body is static, dynamic, or kinematic.
    pub motion: Scene2DMotion,
    /// Multiplier for world gravity.
    pub gravity_scale: f32,
    /// Linear velocity damping per second.
    pub linear_damping: f32,
    /// Angular velocity damping per second.
    pub angular_damping: f32,
    /// Collider description.
    pub collider: Scene2DCollider,
    /// Sensors report overlaps but do not resolve contacts.
    pub sensor: bool,
    /// Coulomb friction coefficient.
    pub friction: f32,
    /// Restitution coefficient, where `1.0` is perfectly elastic.
    pub restitution: f32,
    /// Optional contact-force event threshold in newtons.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_force_threshold: Option<f32>,
}

impl Default for Scene2DPhysics {
    fn default() -> Self {
        Self {
            motion: Scene2DMotion::Static,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            collider: Scene2DCollider::Auto,
            sensor: false,
            friction: 0.5,
            restitution: 0.0,
            contact_force_threshold: None,
        }
    }
}

impl Scene2DPhysics {
    /// Resolves the collider against `shape`, including its pivot offset for
    /// automatic colliders.
    pub fn collider(&self, shape: &Scene2DShape) -> ShapeCollider {
        match &self.collider {
            Scene2DCollider::Auto => shape.collider(),
            explicit => {
                let collider = explicit
                    .explicit_collider_shape()
                    .unwrap_or_else(|| shape.geometry().collider().shape);
                ShapeCollider {
                    shape: collider,
                    offset: Vector2::new(0.0, 0.0),
                }
            }
        }
    }
}

impl Scene2DShape {
    /// Creates a document shape from a runtime [`ShapeDescriptor`] and size.
    ///
    /// This is the geometry-only conversion; ECS conversions in
    /// `ignit_ecs_bridge` also copy the entity transform, ID, label, and
    /// physics declaration.
    pub fn from_descriptor(descriptor: &ShapeDescriptor, size: Vector2<f32>) -> Self {
        Self::new(
            Scene2DShapeKind::from_shape_kind(descriptor.kind),
            [size.x, size.y],
            descriptor.color,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::ShapeDescriptor;

    fn sample_scene() -> Scene2D {
        Scene2D {
            groups: Vec::new(),
            parents: Vec::new(),
            shapes: vec![
                Scene2DShape {
                    id: Some("floor".into()),
                    label: Some("Floor".into()),
                    shape: Scene2DShapeKind::Rect,
                    size: [10.0, 1.0],
                    transform: Scene2DTransform::from_translation([0.0, -2.0]),
                    color: [0.2, 0.3, 0.4, 1.0],
                    z: -5.0,
                    physics: Some(Scene2DPhysics {
                        motion: Scene2DMotion::Static,
                        ..Scene2DPhysics::default()
                    }),
                    ..Scene2DShape::default()
                },
                Scene2DShape {
                    id: Some("ball".into()),
                    label: Some("Ball".into()),
                    shape: Scene2DShapeKind::Circle,
                    size: [1.0, 1.0],
                    transform: Scene2DTransform {
                        position: [2.0, 3.0],
                        rotation: std::f32::consts::FRAC_PI_4,
                        scale: [1.0, 1.0],
                    },
                    color: [0.9, 0.2, 0.2, 1.0],
                    z: 1.0,
                    physics: Some(Scene2DPhysics {
                        motion: Scene2DMotion::Dynamic,
                        collider: Scene2DCollider::Ball { radius: 0.5 },
                        friction: 0.8,
                        restitution: 0.4,
                        ..Scene2DPhysics::default()
                    }),
                    ..Scene2DShape::default()
                },
            ],
            camera: Some(Scene2DCamera::orthographic_at([1.0, 2.0], 64.0)),
            physics: Some(Scene2DPhysicsSettings::default()),
            background: Some([0.05, 0.06, 0.08, 1.0]),
        }
    }

    #[test]
    fn shape_geometry_matches_ignit_2d_semantics() {
        for kind in [
            Scene2DShapeKind::Rect,
            Scene2DShapeKind::Triangle,
            Scene2DShapeKind::Circle,
            Scene2DShapeKind::Polygon { edges: 7 },
        ] {
            let shape = Scene2DShape::new(kind, [2.0, 4.0], [1.0; 4]);
            let expected = ShapeGeometry::new(kind.shape_kind(), Vector2::new(2.0, 4.0));
            assert_eq!(shape.geometry(), expected);
            assert_eq!(shape.collider(), shape.geometry().collider());
            assert_eq!(shape.vertices(), shape.geometry().vertices([1.0; 4]));
        }
    }

    #[test]
    fn polygon_edges_are_clamped_like_shape_geometry() {
        let kind = Scene2DShapeKind::Polygon { edges: 1 };
        assert_eq!(kind.shape_kind(), ShapeKind::Polygon(3));
        assert_eq!(
            Scene2DShapeKind::from_shape_kind(ShapeKind::Polygon(12)),
            Scene2DShapeKind::Polygon { edges: 12 }
        );
    }

    #[test]
    fn pivot_offset_moves_vertices_and_collider_together() {
        let mut shape = Scene2DShape::new(Scene2DShapeKind::Rect, [2.0, 2.0], [1.0; 4]);
        shape.pivot = [0.0, 0.0];
        assert_eq!(shape.pivot_offset(), Vector2::new(1.0, 1.0));

        let bounds_of = |vertices: &[Vertex2D]| {
            let mut min = Vector2::new(f32::INFINITY, f32::INFINITY);
            let mut max = Vector2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
            for vertex in vertices {
                min.x = min.x.min(vertex.position[0]);
                min.y = min.y.min(vertex.position[1]);
                max.x = max.x.max(vertex.position[0]);
                max.y = max.y.max(vertex.position[1]);
            }
            (min, max)
        };
        let (min, max) = bounds_of(&shape.vertices());
        assert!((min.x - 0.0).abs() < 1e-5);
        assert!((min.y - 0.0).abs() < 1e-5);
        assert!((max.x - 2.0).abs() < 1e-5);
        assert!((max.y - 2.0).abs() < 1e-5);

        let (c_min, c_max) = shape.collider().bounds();
        assert!((c_min.x - 0.0).abs() < 1e-5);
        assert!((c_min.y - 0.0).abs() < 1e-5);
        assert!((c_max.x - 2.0).abs() < 1e-5);
        assert!((c_max.y - 2.0).abs() < 1e-5);
    }

    #[test]
    fn transform_and_camera_conversions_round_trip() {
        let transform = Scene2DTransform::new([1.5, -2.0], 0.75, [2.0, 0.5]);
        let runtime: Transform2D = transform.into();
        assert_eq!(runtime.position, Vector2::new(1.5, -2.0));
        assert_eq!(runtime.rotation, 0.75);
        assert_eq!(runtime.scale, Vector2::new(2.0, 0.5));
        assert_eq!(Scene2DTransform::from(runtime), transform);

        let orthographic = Scene2DCamera::orthographic_at([-3.0, 4.0], 48.0);
        let runtime: Camera2D = (&orthographic).into();
        assert_eq!(Scene2DCamera::from(&runtime), orthographic);

        let perspective = Scene2DCamera::perspective([1.0, 2.0, 5.0], 60.0, 0.1, 200.0);
        let runtime: Camera2D = (&perspective).into();
        let back = Scene2DCamera::from(&runtime);
        match back.projection {
            Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            } => {
                assert_eq!(eye, [1.0, 2.0, 5.0]);
                assert!((fov_degrees - 60.0).abs() < 1e-4);
                assert_eq!(near, 0.1);
                assert_eq!(far, 200.0);
            }
            other => panic!("expected perspective, got {other:?}"),
        }
    }

    #[test]
    fn camera_clip_and_collider_convert_round_trip() {
        let clip = ClipRect::new(Vector2::new(3.0, 4.0), Vector2::new(1.0, 2.0));
        let doc: Scene2DClipRect = clip.into();
        assert_eq!(doc.min, [1.0, 2.0]);
        assert_eq!(doc.max, [3.0, 4.0]);
        assert_eq!(ClipRect::from(doc), clip);

        let collider = ColliderShape::ConvexPolygon {
            points: vec![Vector2::new(0.0, 1.0), Vector2::new(-1.0, 0.0)],
        };
        let doc = Scene2DCollider::from_collider_shape(&collider);
        assert_eq!(doc.explicit_collider_shape(), Some(collider));
        assert_eq!(Scene2DCollider::Auto.explicit_collider_shape(), None);
    }

    #[test]
    fn physics_collider_resolves_auto_and_explicit() {
        let shape = Scene2DShape::new(Scene2DShapeKind::Triangle, [2.0, 2.0], [1.0; 4]);
        let auto = Scene2DPhysics::default();
        assert_eq!(auto.collider(&shape), shape.collider());

        let explicit = Scene2DPhysics {
            collider: Scene2DCollider::Ball { radius: 0.75 },
            ..Scene2DPhysics::default()
        };
        assert_eq!(
            explicit.collider(&shape).shape,
            ColliderShape::Ball { radius: 0.75 }
        );
        assert_eq!(explicit.collider(&shape).offset, Vector2::new(0.0, 0.0));
    }

    #[test]
    fn shape_from_descriptor_preserves_kind_size_and_color() {
        let descriptor = ShapeDescriptor::solid_polygon(6, [0.1, 0.2, 0.3, 0.4]);
        let shape = Scene2DShape::from_descriptor(&descriptor, Vector2::new(3.0, 5.0));
        assert_eq!(shape.shape, Scene2DShapeKind::Polygon { edges: 6 });
        assert_eq!(shape.size, [3.0, 5.0]);
        assert_eq!(shape.color, [0.1, 0.2, 0.3, 0.4]);
        assert!(shape.visible);
        assert_eq!(shape.pivot, [0.5, 0.5]);
    }

    #[test]
    fn validates_duplicate_and_empty_shape_ids() {
        let mut scene = sample_scene();
        assert!(scene.validate().is_ok());
        assert!(scene.shape("ball").is_some());
        assert_eq!(scene.shape_index("ball"), Some(1));

        scene.shapes[1].id = Some("floor".into());
        assert!(scene.validate().unwrap_err().contains("duplicate"));

        scene.shapes[1].id = Some("  ".into());
        assert!(scene.validate().unwrap_err().contains("empty"));
    }
    #[test]
    fn groups_parent_shapes_validate_and_round_trip() {
        let mut scene = sample_scene();
        scene.groups.push(Scene2DGroup {
            id: Some("group".into()),
            label: Some("Rig".into()),
            transform: Scene2DTransform {
                position: [5.0, 0.0],
                rotation: std::f32::consts::FRAC_PI_2,
                scale: [2.0, 2.0],
            },
        });
        scene.set_parent("ball", Some("group")).unwrap();
        assert_eq!(scene.parent_of("ball"), Some("group"));
        assert_eq!(scene.children_of("group"), vec!["ball"]);
        let world = scene.shape_world_transform(scene.shape("ball").unwrap());
        // ball local (2,3) rotated +90°, scaled 2, translated (5,0)
        assert!((world.position[0] - (-1.0)).abs() < 1e-4, "{world:?}");
        assert!((world.position[1] - 4.0).abs() < 1e-4, "{world:?}");
        assert!(
            (world.rotation - (std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4)).abs()
                < 1e-4
        );
        assert_eq!(world.scale, [2.0, 2.0]);
        let local = scene.local_position_for_world_point("ball", world.position);
        assert!((local[0] - 2.0).abs() < 1e-4, "{local:?}");
        assert!((local[1] - 3.0).abs() < 1e-4, "{local:?}");

        assert!(scene.set_parent("ball", Some("ball")).is_err());
        scene.set_parent("ball", None::<&str>).unwrap();
        assert!(scene.parent_of("ball").is_none());
        scene.set_parent("ball", Some("group")).unwrap();
        scene.set_parent("group", Some("ball")).unwrap_err();
        assert!(scene.validate().is_ok());

        assert_eq!(scene.clone().groups, scene.groups);
    }

    #[test]
    fn hierarchy_validation_rejects_unknown_and_cyclic_parents() {
        let mut scene = sample_scene();
        scene.parents.push(Scene2DParent {
            child: "ball".into(),
            parent: "missing".into(),
        });
        assert!(
            scene
                .validate_hierarchy()
                .unwrap_err()
                .contains("unknown parent")
        );
        scene.parents.clear();
        scene.parents.push(Scene2DParent {
            child: "ball".into(),
            parent: "floor".into(),
        });
        assert!(
            scene
                .validate_hierarchy()
                .unwrap_err()
                .contains("not a group")
        );
        scene.parents.clear();
        scene.groups.push(Scene2DGroup {
            id: Some("group".into()),
            ..Scene2DGroup::default()
        });
        scene.parents.push(Scene2DParent {
            child: "group".into(),
            parent: "group".into(),
        });
        assert!(scene.validate_hierarchy().is_err());
    }
}
