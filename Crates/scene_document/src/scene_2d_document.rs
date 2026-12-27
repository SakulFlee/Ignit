//! `EditorDocument` implementation for unified 2D scene documents.

use std::collections::HashSet;
use std::path::Path;

use ignit_2d::document::{
    Scene2D, Scene2DCameraProjection, Scene2DMotion, Scene2DPhysics, Scene2DShape, Scene2DShapeKind,
};
use ignit_editor::{
    Diagnostic, EditorCommand, EditorDocument, OutlinerItem, PropertyDescriptor, PropertyKind,
    PropertyValue, Selection, Snapshot,
};
use ignit_serialization::DocumentFormat;

use crate::document::{SceneDocument, SceneKind};
use crate::layers;

/// Reserved outliner/selection ID for the 2D scene camera.
pub const SCENE_2D_CAMERA_ID: &str = "__scene2d_camera";
/// Reserved outliner/selection ID for 2D physics world settings.
pub const SCENE_2D_PHYSICS_ID: &str = "__scene2d_physics";

#[derive(Clone, Debug)]
struct Scene2DSnapshot {
    document: SceneDocument,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

/// One editable 2D scene document backed by the unified scene envelope.
///
/// The document wraps a [`SceneDocument`] whose content is [`Scene2D`], so
/// saving writes the canonical unified scene format (including layer
/// references) in the destination path's format. Outliner rows expose shapes
/// plus optional camera and physics rows; properties edit shape geometry,
/// transforms, colors, visibility, z-order, physics declarations, camera
/// projection, and physics world settings. Structural commands add, remove,
/// duplicate, and reorder shapes, and snapshots drive undo/redo through
/// [`ignit_editor::EditorShell`].
#[derive(Clone, Debug)]
pub struct Scene2DEditorDocument {
    document: SceneDocument,
    path: Option<String>,
    title: String,
    selection: Selection,
    revision: u64,
    dirty: bool,
    diagnostics: Vec<Diagnostic>,
}

impl Scene2DEditorDocument {
    /// Wraps a 2D scene in a unified 2D scene document, assigning unique IDs
    /// to unnamed shapes.
    pub fn new(scene: Scene2D) -> Self {
        let mut document = SceneDocument::scene_2d(scene);
        if let Some(content) = document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        Self {
            document,
            path: None,
            title: "Untitled 2D Scene".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics: Vec::new(),
        }
    }

    /// Wraps an existing unified scene document, requiring [`SceneKind::Scene2D`].
    pub fn from_document(mut document: SceneDocument) -> Result<Self, String> {
        if document.kind != SceneKind::Scene2D || document.as_scene_2d().is_none() {
            return Err("expected a Scene2D scene document".to_string());
        }
        if let Some(content) = document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        document.validate().map_err(|error| error.to_string())?;
        let mut editor = Self {
            document,
            path: None,
            title: "Untitled 2D Scene".to_string(),
            selection: Selection::none(),
            revision: 1,
            dirty: false,
            diagnostics: Vec::new(),
        };
        editor.refresh_diagnostics();
        Ok(editor)
    }

    /// Parses a unified scene document source and requires 2D content.
    pub fn from_source(source: &str, format: DocumentFormat) -> Result<Self, String> {
        let document =
            SceneDocument::from_source(source, format).map_err(|error| error.to_string())?;
        Self::from_document(document)
    }

    /// Parses a unified scene document from RON source text.
    pub fn from_ron(source: &str) -> Result<Self, String> {
        Self::from_source(source, DocumentFormat::Ron)
    }

    /// Loads a scene document from a filesystem or asset-root path.
    ///
    /// Legacy 3D/UI files are rejected after loading because this document
    /// type only edits 2D scenes.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let document = SceneDocument::load(path).map_err(|error| error.to_string())?;
        let mut editor = Self::from_document(document)?;
        editor.set_path(path.to_string_lossy().into_owned());
        Ok(editor)
    }

    /// Borrows the underlying unified scene document.
    pub fn document(&self) -> &SceneDocument {
        &self.document
    }

    /// Ordered layer references attached to this scene.
    pub fn layers(&self) -> &[crate::SceneLayer] {
        &self.document.layers
    }

    /// Adds a visible layer reference for `path`, returning its outliner ID.
    pub fn add_layer(&mut self, path: &str) -> Result<String, String> {
        let layer = layers::layer_for_path(&self.document.layers, path);
        let id = layer.id.clone();
        let mut candidate = self.document.clone();
        candidate.layers.push(layer);
        candidate
            .validate_with_path(self.path.as_deref().unwrap_or(""))
            .map_err(|error| error.to_string())?;
        self.document = candidate;
        let selection = layers::layer_selection_id(&id);
        self.selection = Selection::single(selection.clone());
        self.touch();
        self.refresh_diagnostics();
        Ok(selection)
    }

    /// Borrows the 2D scene content.
    pub fn scene(&self) -> &Scene2D {
        self.document
            .as_scene_2d()
            .expect("Scene2DEditorDocument always holds Scene2D content")
    }

    /// Mutable access to the 2D scene content.
    ///
    /// Directly mutating the scene bypasses dirty/revision tracking; prefer
    /// [`EditorDocument::set_property`] and [`EditorDocument::command`] for
    /// shell-integrated edits.
    pub fn scene_mut(&mut self) -> &mut Scene2D {
        self.document
            .as_scene_2d_mut()
            .expect("Scene2DEditorDocument always holds Scene2D content")
    }

    /// Document path loaded from or saved to, if any.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// Updates the document path and tab title.
    pub fn set_path(&mut self, path: impl Into<String>) {
        let path = path.into();
        let title = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        self.path = Some(path);
        self.title = title;
    }

    /// Serializes the unified scene document in `format`.
    pub fn to_source(&self, format: DocumentFormat) -> Result<String, String> {
        self.document
            .to_source(format)
            .map_err(|error| error.to_string())
    }

    /// Serializes the unified scene document as canonical RON.
    pub fn to_ron(&self) -> Result<String, String> {
        self.to_source(DocumentFormat::Ron)
    }

    /// Index of the selected shape, if a shape is selected.
    pub fn selected_shape(&self) -> Option<usize> {
        let id = self.selection.primary()?;
        self.scene().shape_index(id)
    }

    /// The selected shape, if a shape is selected.
    pub fn selected_shape_entry(&self) -> Option<&Scene2DShape> {
        self.scene().shapes.get(self.selected_shape()?)
    }

    /// Whether the 2D camera is selected.
    pub fn is_camera_selected(&self) -> bool {
        self.selection.primary() == Some(SCENE_2D_CAMERA_ID) && self.scene().camera.is_some()
    }

    /// Whether 2D physics world settings are selected.
    pub fn is_physics_selected(&self) -> bool {
        self.selection.primary() == Some(SCENE_2D_PHYSICS_ID) && self.scene().physics.is_some()
    }

    /// Adds a shape, assigning a unique ID when absent or duplicated, selects
    /// it, and returns its ID.
    pub fn add_shape(&mut self, mut shape: Scene2DShape) -> String {
        let id = match shape.id.take().filter(|id| !id.trim().is_empty()) {
            Some(id) if !self.existing_ids().contains(&id) => id,
            _ => self.unique_id("shape"),
        };
        shape.id = Some(id.clone());
        self.scene_mut().shapes.push(shape);
        self.selection = Selection::single(id.clone());
        self.touch();
        self.refresh_diagnostics();
        id
    }

    fn existing_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        ids.insert(SCENE_2D_CAMERA_ID.to_string());
        ids.insert(SCENE_2D_PHYSICS_ID.to_string());
        for shape in &self.scene().shapes {
            if let Some(id) = &shape.id {
                ids.insert(id.clone());
            }
        }
        ids
    }

    fn unique_id(&self, base: &str) -> String {
        let ids = self.existing_ids();
        if !ids.contains(base) {
            return base.to_string();
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !ids.contains(&candidate) {
                return candidate;
            }
        }
        unreachable!()
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.dirty = true;
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics.clear();
        if let Err(message) = self.document.validate() {
            self.diagnostics
                .push(Diagnostic::error(message.to_string()));
        }
        if let Some(path) = self.path.as_deref()
            && let Err(message) = self.document.validate_with_path(path)
        {
            self.diagnostics
                .push(Diagnostic::error(message.to_string()));
        }
    }

    fn rename_selected_shape(&mut self, to: &str) -> Result<(), String> {
        let index = self
            .selected_shape()
            .ok_or_else(|| "no shape selected".to_string())?;
        let to = to.trim();
        if to.is_empty() {
            return Err("shape ID cannot be empty".to_string());
        }
        if to == SCENE_2D_CAMERA_ID || to == SCENE_2D_PHYSICS_ID {
            return Err(format!("shape ID '{to}' is reserved"));
        }
        if self
            .scene()
            .shapes
            .iter()
            .enumerate()
            .any(|(candidate, shape)| candidate != index && shape.id.as_deref() == Some(to))
        {
            return Err(format!("duplicate shape ID '{to}'"));
        }
        self.scene_mut().shapes[index].id = Some(to.to_string());
        self.selection = Selection::single(to);
        Ok(())
    }

    fn shape_properties(&self, index: usize, out: &mut Vec<PropertyDescriptor>) {
        let shape = &self.scene().shapes[index];
        let id = shape.id.clone().unwrap_or_default();
        out.push(text_property("scene2d.id", "ID", "Identity", id));
        out.push(text_property(
            "scene2d.label",
            "Label",
            "Identity",
            shape.label.clone().unwrap_or_default(),
        ));
        out.push(choice_property(
            "scene2d.shape.kind",
            "Shape",
            "Shape",
            shape.shape.label(),
            ["Rect", "Triangle", "Circle", "Polygon"],
        ));
        if let Scene2DShapeKind::Polygon { edges } = shape.shape {
            out.push(PropertyDescriptor::new(
                "scene2d.shape.polygon_edges",
                "Edges",
                "Shape",
                PropertyValue::Integer(i64::from(edges)),
                PropertyKind::Integer {
                    min: Some(3),
                    max: None,
                },
            ));
        }
        out.push(number_property(
            "scene2d.size.x",
            "Width",
            "Shape",
            f64::from(shape.size[0]),
        ));
        out.push(number_property(
            "scene2d.size.y",
            "Height",
            "Shape",
            f64::from(shape.size[1]),
        ));
        out.push(number_property(
            "scene2d.position.x",
            "X",
            "Transform",
            f64::from(shape.transform.position[0]),
        ));
        out.push(number_property(
            "scene2d.position.y",
            "Y",
            "Transform",
            f64::from(shape.transform.position[1]),
        ));
        out.push(number_property(
            "scene2d.rotation",
            "Rotation",
            "Transform",
            f64::from(shape.transform.rotation_degrees()),
        ));
        out.push(number_property(
            "scene2d.scale.x",
            "Scale X",
            "Transform",
            f64::from(shape.transform.scale[0]),
        ));
        out.push(number_property(
            "scene2d.scale.y",
            "Scale Y",
            "Transform",
            f64::from(shape.transform.scale[1]),
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.color",
            "Color",
            "Appearance",
            PropertyValue::Color(shape.color),
            PropertyKind::Color,
        ));
        out.push(number_property(
            "scene2d.z",
            "Z order",
            "Appearance",
            f64::from(shape.z),
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.visible",
            "Visible",
            "Appearance",
            PropertyValue::Bool(shape.visible),
            PropertyKind::Bool,
        ));
        out.push(PropertyDescriptor::new(
            "scene2d.physics.enabled",
            "Physics",
            "Physics",
            PropertyValue::Bool(shape.physics.is_some()),
            PropertyKind::Bool,
        ));
        if let Some(physics) = &shape.physics {
            out.push(choice_property(
                "scene2d.physics.motion",
                "Motion",
                "Physics",
                motion_label(physics.motion),
                ["Static", "Dynamic", "Kinematic"],
            ));
            out.push(number_property(
                "scene2d.physics.gravity_scale",
                "Gravity scale",
                "Physics",
                f64::from(physics.gravity_scale),
            ));
            out.push(number_property(
                "scene2d.physics.linear_damping",
                "Linear damping",
                "Physics",
                f64::from(physics.linear_damping),
            ));
            out.push(number_property(
                "scene2d.physics.angular_damping",
                "Angular damping",
                "Physics",
                f64::from(physics.angular_damping),
            ));
            out.push(PropertyDescriptor::new(
                "scene2d.physics.sensor",
                "Sensor",
                "Physics",
                PropertyValue::Bool(physics.sensor),
                PropertyKind::Bool,
            ));
            out.push(number_property(
                "scene2d.physics.friction",
                "Friction",
                "Physics",
                f64::from(physics.friction),
            ));
            out.push(bounded_number_property(
                "scene2d.physics.restitution",
                "Restitution",
                "Physics",
                f64::from(physics.restitution),
                0.0,
                1.0,
                0.05,
            ));
        }
    }

    fn camera_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(camera) = &self.scene().camera else {
            return;
        };
        let projection = match camera.projection {
            Scene2DCameraProjection::Orthographic { .. } => "Orthographic",
            Scene2DCameraProjection::Perspective { .. } => "Perspective",
        };
        out.push(choice_property(
            "scene2d.camera.projection",
            "Projection",
            "Camera",
            projection,
            ["Orthographic", "Perspective"],
        ));
        match &camera.projection {
            Scene2DCameraProjection::Orthographic {
                eye,
                zoom,
                near,
                far,
            } => {
                out.push(number_property(
                    "scene2d.camera.eye.x",
                    "Eye X",
                    "Camera",
                    f64::from(eye[0]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.y",
                    "Eye Y",
                    "Camera",
                    f64::from(eye[1]),
                ));
                out.push(number_property(
                    "scene2d.camera.zoom",
                    "Zoom",
                    "Camera",
                    f64::from(*zoom),
                ));
                out.push(number_property(
                    "scene2d.camera.near",
                    "Near",
                    "Camera",
                    f64::from(*near),
                ));
                out.push(number_property(
                    "scene2d.camera.far",
                    "Far",
                    "Camera",
                    f64::from(*far),
                ));
            }
            Scene2DCameraProjection::Perspective {
                eye,
                fov_degrees,
                near,
                far,
            } => {
                out.push(number_property(
                    "scene2d.camera.eye.x",
                    "Eye X",
                    "Camera",
                    f64::from(eye[0]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.y",
                    "Eye Y",
                    "Camera",
                    f64::from(eye[1]),
                ));
                out.push(number_property(
                    "scene2d.camera.eye.z",
                    "Eye Z",
                    "Camera",
                    f64::from(eye[2]),
                ));
                out.push(number_property(
                    "scene2d.camera.fov_degrees",
                    "FOV",
                    "Camera",
                    f64::from(*fov_degrees),
                ));
                out.push(number_property(
                    "scene2d.camera.near",
                    "Near",
                    "Camera",
                    f64::from(*near),
                ));
                out.push(number_property(
                    "scene2d.camera.far",
                    "Far",
                    "Camera",
                    f64::from(*far),
                ));
            }
        }
    }

    fn physics_properties(&self, out: &mut Vec<PropertyDescriptor>) {
        let Some(physics) = &self.scene().physics else {
            return;
        };
        out.push(number_property(
            "scene2d.physics.gravity.x",
            "Gravity X",
            "Physics World",
            f64::from(physics.gravity[0]),
        ));
        out.push(number_property(
            "scene2d.physics.gravity.y",
            "Gravity Y",
            "Physics World",
            f64::from(physics.gravity[1]),
        ));
        out.push(number_property(
            "scene2d.physics.rate_hz",
            "Rate (Hz)",
            "Physics World",
            f64::from(physics.rate_hz),
        ));
        out.push(number_property(
            "scene2d.physics.pixels_per_meter",
            "Pixels / metre",
            "Physics World",
            f64::from(physics.pixels_per_meter),
        ));
    }

    fn set_shape_property(
        &mut self,
        index: usize,
        id: &str,
        value: &PropertyValue,
    ) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        match id {
            "scene2d.id" => {
                let to = value.text().unwrap_or_default().to_string();
                let current = self.scene().shapes[index].id.clone().unwrap_or_default();
                if to != current {
                    self.selection = Selection::single(current);
                    self.rename_selected_shape(&to)?;
                }
            }
            "scene2d.label" => {
                let text = value.text().unwrap_or_default().to_string();
                self.scene_mut().shapes[index].label = (!text.is_empty()).then_some(text);
            }
            "scene2d.shape.kind" => {
                let shape = &mut self.scene_mut().shapes[index];
                shape.shape = match value.text().unwrap_or_default() {
                    "Rect" | "rect" => Scene2DShapeKind::Rect,
                    "Triangle" | "triangle" => Scene2DShapeKind::Triangle,
                    "Circle" | "circle" => Scene2DShapeKind::Circle,
                    "Polygon" | "polygon" => {
                        let edges = match shape.shape {
                            Scene2DShapeKind::Polygon { edges } => edges,
                            _ => 6,
                        };
                        Scene2DShapeKind::Polygon { edges }
                    }
                    other => return Err(format!("unknown 2D shape kind '{other}'")),
                };
            }
            "scene2d.shape.polygon_edges" => {
                let edges = value
                    .integer()
                    .map(|edges| edges.max(3) as u32)
                    .ok_or_else(|| "expected an integer".to_string())?;
                let shape = &mut self.scene_mut().shapes[index];
                match &mut shape.shape {
                    Scene2DShapeKind::Polygon { edges: current } => *current = edges,
                    _ => return Err("polygon edges require a Polygon shape".to_string()),
                }
            }
            "scene2d.size.x" => self.scene_mut().shapes[index].size[0] = number()?.max(0.0),
            "scene2d.size.y" => self.scene_mut().shapes[index].size[1] = number()?.max(0.0),
            "scene2d.position.x" => {
                self.scene_mut().shapes[index].transform.position[0] = number()?
            }
            "scene2d.position.y" => {
                self.scene_mut().shapes[index].transform.position[1] = number()?
            }
            "scene2d.rotation" => {
                let degrees = value
                    .number()
                    .ok_or_else(|| "expected a number".to_string())?
                    as f32;
                self.scene_mut().shapes[index]
                    .transform
                    .set_rotation_degrees(degrees);
            }
            "scene2d.scale.x" => self.scene_mut().shapes[index].transform.scale[0] = number()?,
            "scene2d.scale.y" => self.scene_mut().shapes[index].transform.scale[1] = number()?,
            "scene2d.color" => {
                let color = value
                    .color()
                    .ok_or_else(|| "expected a color".to_string())?;
                self.scene_mut().shapes[index].color = color;
            }
            "scene2d.z" => self.scene_mut().shapes[index].z = number()?,
            "scene2d.visible" => {
                let visible = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                self.scene_mut().shapes[index].visible = visible;
            }
            "scene2d.physics.enabled" => {
                let enabled = value
                    .bool()
                    .ok_or_else(|| "expected a boolean".to_string())?;
                let shape = &mut self.scene_mut().shapes[index];
                if enabled {
                    if shape.physics.is_none() {
                        shape.physics = Some(Scene2DPhysics::default());
                    }
                } else {
                    shape.physics = None;
                }
            }
            id if id.starts_with("scene2d.physics.") => {
                let shape = &mut self.scene_mut().shapes[index];
                let physics = shape.physics.get_or_insert_with(Scene2DPhysics::default);
                match id {
                    "scene2d.physics.motion" => {
                        physics.motion = match value.text().unwrap_or_default() {
                            "Static" | "static" => Scene2DMotion::Static,
                            "Dynamic" | "dynamic" => Scene2DMotion::Dynamic,
                            "Kinematic" | "kinematic" => Scene2DMotion::Kinematic,
                            other => return Err(format!("unknown 2D motion kind '{other}'")),
                        };
                    }
                    "scene2d.physics.gravity_scale" => physics.gravity_scale = number()?,
                    "scene2d.physics.linear_damping" => physics.linear_damping = number()?.max(0.0),
                    "scene2d.physics.angular_damping" => {
                        physics.angular_damping = number()?.max(0.0)
                    }
                    "scene2d.physics.sensor" => {
                        physics.sensor = value
                            .bool()
                            .ok_or_else(|| "expected a boolean".to_string())?;
                    }
                    "scene2d.physics.friction" => physics.friction = number()?.max(0.0),
                    "scene2d.physics.restitution" => {
                        physics.restitution = number()?.clamp(0.0, 1.0)
                    }
                    _ => return Ok(false),
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_camera_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        let camera = self
            .scene_mut()
            .camera
            .as_mut()
            .ok_or_else(|| "no 2D camera".to_string())?;
        match id {
            "scene2d.camera.projection" => {
                let target = value.text().unwrap_or_default();
                match (&camera.projection, target) {
                    (Scene2DCameraProjection::Orthographic { .. }, "Orthographic")
                    | (Scene2DCameraProjection::Perspective { .. }, "Perspective") => {}
                    (
                        Scene2DCameraProjection::Orthographic { eye, near, far, .. },
                        "Perspective",
                    ) => {
                        camera.projection = Scene2DCameraProjection::Perspective {
                            eye: [eye[0], eye[1], 0.0],
                            fov_degrees: 45.0,
                            near: *near,
                            far: *far,
                        };
                    }
                    (
                        Scene2DCameraProjection::Perspective { eye, near, far, .. },
                        "Orthographic",
                    ) => {
                        camera.projection = Scene2DCameraProjection::Orthographic {
                            eye: [eye[0], eye[1]],
                            zoom: 1.0,
                            near: *near,
                            far: *far,
                        };
                    }
                    _ => return Err(format!("unknown 2D camera projection '{target}'")),
                }
            }
            _ => match &mut camera.projection {
                Scene2DCameraProjection::Orthographic {
                    eye,
                    zoom,
                    near,
                    far,
                } => match id {
                    "scene2d.camera.eye.x" => eye[0] = number()?,
                    "scene2d.camera.eye.y" => eye[1] = number()?,
                    "scene2d.camera.zoom" => *zoom = number()?.max(f32::EPSILON),
                    "scene2d.camera.near" => *near = number()?,
                    "scene2d.camera.far" => *far = number()?,
                    _ => return Ok(false),
                },
                Scene2DCameraProjection::Perspective {
                    eye,
                    fov_degrees,
                    near,
                    far,
                } => match id {
                    "scene2d.camera.eye.x" => eye[0] = number()?,
                    "scene2d.camera.eye.y" => eye[1] = number()?,
                    "scene2d.camera.eye.z" => eye[2] = number()?,
                    "scene2d.camera.fov_degrees" => *fov_degrees = number()?,
                    "scene2d.camera.near" => *near = number()?,
                    "scene2d.camera.far" => *far = number()?,
                    _ => return Ok(false),
                },
            },
        }
        Ok(true)
    }

    fn set_physics_property(&mut self, id: &str, value: &PropertyValue) -> Result<bool, String> {
        let number = || {
            value
                .number()
                .map(|number| number as f32)
                .ok_or_else(|| "expected a number".to_string())
        };
        let physics = self
            .scene_mut()
            .physics
            .as_mut()
            .ok_or_else(|| "no 2D physics settings".to_string())?;
        match id {
            "scene2d.physics.gravity.x" => physics.gravity[0] = number()?,
            "scene2d.physics.gravity.y" => physics.gravity[1] = number()?,
            "scene2d.physics.rate_hz" => physics.rate_hz = number()?.max(f32::EPSILON),
            "scene2d.physics.pixels_per_meter" => {
                physics.pixels_per_meter = number()?.max(f32::EPSILON)
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl EditorDocument for Scene2DEditorDocument {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn kind(&self) -> &'static str {
        "scene_2d"
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::new(Scene2DSnapshot {
            document: self.document.clone(),
            selection: self.selection.clone(),
            revision: self.revision,
            dirty: self.dirty,
            diagnostics: self.diagnostics.clone(),
        })
    }

    fn restore(&mut self, snapshot: Snapshot) -> Result<(), String> {
        let snapshot = snapshot
            .get::<Scene2DSnapshot>()
            .ok_or("snapshot does not belong to a 2D scene document")?;
        if snapshot.document.kind != SceneKind::Scene2D || snapshot.document.as_scene_2d().is_none()
        {
            return Err("snapshot does not contain Scene2D content".to_string());
        }
        self.document = snapshot.document;
        self.selection = snapshot.selection;
        self.revision = snapshot.revision;
        self.dirty = snapshot.dirty;
        self.diagnostics = snapshot.diagnostics;
        Ok(())
    }

    fn state_revision(&self) -> u64 {
        self.revision
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_saved(&mut self) {
        self.dirty = false;
    }

    fn save_to(&mut self, path: &str) -> Result<(), String> {
        if let Some(content) = self.document.as_scene_2d_mut() {
            ensure_ids(content);
        }
        let source = self.to_source(DocumentFormat::from_path(path))?;
        ignit_editor::atomic_write(Path::new(path), &source).map_err(|error| {
            let message = format!("saving '{path}' failed: {error}");
            self.diagnostics.push(Diagnostic::error(message.clone()));
            message
        })?;
        self.set_path(path);
        self.refresh_diagnostics();
        Ok(())
    }

    fn outliner(&self) -> Vec<OutlinerItem> {
        let mut items = Vec::new();
        let shape_count = self.scene().shapes.len();
        let has_tail = self.scene().camera.is_some() || self.scene().physics.is_some();
        for (index, shape) in self.scene().shapes.iter().enumerate() {
            let id = shape.id.as_deref().unwrap_or("shape");
            let label = shape.label.as_deref().unwrap_or(id);
            let mut item = OutlinerItem::new(id, format!("[shape] {id} · {label}"), 0);
            item.is_last = !has_tail && index + 1 == shape_count;
            items.push(item);
        }
        if self.scene().camera.is_some() {
            let mut item = OutlinerItem::new(SCENE_2D_CAMERA_ID, "[camera] 2D camera", 0);
            item.is_last = self.scene().physics.is_none();
            items.push(item);
        }
        if self.scene().physics.is_some() {
            let mut item = OutlinerItem::new(SCENE_2D_PHYSICS_ID, "[physics] 2D physics", 0);
            item.is_last = true;
            items.push(item);
        }
        if !self.document.layers.is_empty() {
            if !items.is_empty() {
                layers::link_appended_layers(&mut items);
            }
            items.extend(layers::outliner_items(&self.document.layers));
        }
        items
    }

    fn selection(&self) -> Selection {
        self.selection.clone()
    }

    fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
        if let Some(id) = self.selection.primary()
            && !layers::is_layer_selected(&self.document.layers, id)
            && self.scene().shape_index(id).is_none()
            && id != SCENE_2D_CAMERA_ID
            && id != SCENE_2D_PHYSICS_ID
        {
            self.selection = Selection::none();
        }
    }

    fn properties(&self) -> Vec<PropertyDescriptor> {
        let mut properties = Vec::new();
        if let Some(selection) = self.selection.primary()
            && let Some(layer) = layers::selected_layer(&self.document.layers, selection)
        {
            return layers::properties(layer);
        }
        if self.is_camera_selected() {
            self.camera_properties(&mut properties);
        } else if self.is_physics_selected() {
            self.physics_properties(&mut properties);
        } else if let Some(index) = self.selected_shape() {
            self.shape_properties(index, &mut properties);
        }
        properties
    }

    fn set_property(&mut self, id: &str, value: PropertyValue) -> Result<(), String> {
        if let Some(selection) = self.selection.primary().map(str::to_string) {
            let renamed_id =
                (id == "layer.id").then(|| value.text().unwrap_or_default().trim().to_string());
            if layers::set_property(&mut self.document.layers, &selection, id, &value)? {
                if let Some(new_id) = renamed_id {
                    self.selection = Selection::single(layers::layer_selection_id(&new_id));
                }
                self.touch();
                self.refresh_diagnostics();
                return Ok(());
            }
        }
        let handled = if self.is_camera_selected() {
            self.set_camera_property(id, &value)?
        } else if self.is_physics_selected() {
            self.set_physics_property(id, &value)?
        } else if let Some(index) = self.selected_shape() {
            self.set_shape_property(index, id, &value)?
        } else {
            false
        };
        if !handled {
            return Err(format!("unknown 2D scene property '{id}'"));
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn command(&mut self, command: EditorCommand) -> Result<(), String> {
        match command {
            EditorCommand::AddItem | EditorCommand::AddSibling => {
                let id = self.unique_id("shape");
                let shape = Scene2DShape {
                    id: Some(id.clone()),
                    label: Some("New shape".to_string()),
                    ..Scene2DShape::default()
                };
                self.scene_mut().shapes.push(shape);
                self.selection = Selection::single(id);
            }
            EditorCommand::RemoveSelection => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && layers::remove_selected(&mut self.document.layers, &selection)
                {
                    self.selection = Selection::none();
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                if let Some(index) = self.selected_shape() {
                    self.scene_mut().shapes.remove(index);
                } else if self.is_camera_selected() {
                    self.scene_mut().camera = None;
                } else if self.is_physics_selected() {
                    self.scene_mut().physics = None;
                } else {
                    return Err("nothing selected".to_string());
                }
                self.selection = Selection::none();
            }
            EditorCommand::DuplicateSelection => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && let Some(duplicate) =
                        layers::duplicate(&mut self.document.layers, &selection)
                {
                    self.selection = Selection::single(duplicate);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                let Some(index) = self.selected_shape() else {
                    return Err("nothing duplicable selected".to_string());
                };
                let mut copy = self.scene().shapes[index].clone();
                let id = self.unique_id("shape");
                copy.id = Some(id.clone());
                self.scene_mut().shapes.insert(index + 1, copy);
                self.selection = Selection::single(id);
            }
            EditorCommand::MoveUp | EditorCommand::MoveDown => {
                if let Some(selection) = self.selection.primary().map(str::to_string)
                    && layers::parse_layer_selection_id(&selection).is_some()
                {
                    let delta = if command == EditorCommand::MoveUp {
                        -1
                    } else {
                        1
                    };
                    layers::move_selected(&mut self.document.layers, &selection, delta);
                    self.touch();
                    self.refresh_diagnostics();
                    return Ok(());
                }
                if let Some(index) = self.selected_shape() {
                    let len = self.scene().shapes.len();
                    let target = if command == EditorCommand::MoveUp {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < len).then_some(index + 1)
                    };
                    if let Some(target) = target {
                        self.scene_mut().shapes.swap(index, target);
                    }
                }
            }
            EditorCommand::ReparentOut => {}
        }
        self.touch();
        self.refresh_diagnostics();
        Ok(())
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }
}

fn ensure_ids(scene: &mut Scene2D) {
    let mut ids: HashSet<String> = HashSet::new();
    ids.insert(SCENE_2D_CAMERA_ID.to_string());
    ids.insert(SCENE_2D_PHYSICS_ID.to_string());
    for index in 0..scene.shapes.len() {
        let current = scene.shapes[index].id.clone();
        let needs_id = match &current {
            Some(id) if !id.trim().is_empty() && !ids.contains(id) => {
                ids.insert(id.clone());
                false
            }
            _ => true,
        };
        if needs_id {
            let base = format!("shape_{index}");
            let id = unique_with(&mut ids, &base);
            scene.shapes[index].id = Some(id);
        }
    }
}

fn unique_with(ids: &mut HashSet<String>, base: &str) -> String {
    if !ids.contains(base) {
        ids.insert(base.to_string());
        return base.to_string();
    }
    for index in 2.. {
        let candidate = format!("{base}_{index}");
        if !ids.contains(&candidate) {
            ids.insert(candidate.clone());
            return candidate;
        }
    }
    unreachable!()
}

fn text_property(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: impl Into<String>,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Text(value.into()),
        PropertyKind::Text,
    )
}

fn number_property(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: f64,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Number(value),
        PropertyKind::number(),
    )
}

fn bounded_number_property(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Number(value),
        PropertyKind::bounded_number(min, max, step),
    )
}

fn choice_property(
    id: impl Into<String>,
    label: impl Into<String>,
    group: impl Into<String>,
    value: impl Into<String>,
    options: impl IntoIterator<Item = impl Into<String>>,
) -> PropertyDescriptor {
    PropertyDescriptor::new(
        id,
        label,
        group,
        PropertyValue::Choice(value.into()),
        PropertyKind::choice(options),
    )
}

fn motion_label(motion: Scene2DMotion) -> &'static str {
    match motion {
        Scene2DMotion::Static => "Static",
        Scene2DMotion::Dynamic => "Dynamic",
        Scene2DMotion::Kinematic => "Kinematic",
    }
}
