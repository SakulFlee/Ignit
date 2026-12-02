//! Standalone scene editor module: docked chrome, 3D viewport, and preview.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use cgmath::{InnerSpace, Matrix4, Point3, Rad, SquareMatrix, Vector3, Vector4};
use ignit_app::{Module, UiSystem};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CameraStore, LightDescriptor, LightDirty, ModelDescriptor,
    ModelDirty, ModelInstances, Position, Rotation,
};
use ignit_editor::{
    DiagnosticSeverity, DocumentId, EditorCommand, EditorDocument, EditorProject, EditorShell,
    PropertyDescriptor, PropertyKind, PropertyValue, Selection,
};
use ignit_light::LightType;
use ignit_procgeo::scene::{EntityDescriptor, SceneBuilder, SceneShape};
use ignit_ui::{
    UiBuilder, UiColor, UiDirty, UiDockAxis, UiDockLayout, UiDockNode, UiDockState, UiDocumentNode,
    UiEdges, UiEvent, UiForest, UiFrameInput, UiHandle, UiInputState, UiKey, UiLayout, UiPoint,
    UiRect, UiSize, UiStyle, UiTextStyle, UiView, UiViewportRect,
};
use ignit_ui_editor::chrome;

use crate::document::SceneEditorDocument;

const ROOT: &str = "scene_editor_root";
const TOPBAR: &str = "scene_topbar";
const OUTLINER: &str = "scene_outliner";
const INSPECTOR: &str = "scene_inspector";
const DIAGNOSTICS: &str = "scene_diagnostics";
const OUTLINER_BODY: &str = "scene_outliner_body";
const INSPECTOR_BODY: &str = "scene_inspector_body";
const DIAGNOSTICS_BODY: &str = "scene_diagnostics_body";
const OUTLINER_LIST: &str = "scene_outliner_list";
const INSPECTOR_LIST: &str = "scene_inspector_list";
const DIAGNOSTICS_LIST: &str = "scene_diagnostics_list";
const SELECTION_MARKER: &str = "scene_selection_marker";
const STATUS: &str = "scene_status";

/// Configuration for the standalone scene editor.
#[derive(Clone, Debug)]
pub struct SceneEditorSettings {
    pub title: String,
    pub document_path: Option<String>,
    pub layout_path: Option<String>,
    pub starter: Option<String>,
    pub view_width: f32,
    pub view_height: f32,
}

impl Default for SceneEditorSettings {
    fn default() -> Self {
        Self {
            title: "Ignit Scene Editor".to_string(),
            document_path: Some("Assets/Scenes/scene_demo.ron".to_string()),
            layout_path: Some("editor_scene_layout.ron".to_string()),
            starter: None,
            view_width: 1440.0,
            view_height: 900.0,
        }
    }
}

impl SceneEditorSettings {
    pub fn with_document(path: impl Into<String>) -> Self {
        Self {
            document_path: Some(path.into()),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug)]
struct OrbitCamera {
    target: Point3<f32>,
    yaw: f32,
    pitch: f32,
    distance: f32,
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
    fn position(&self) -> Point3<f32> {
        let horizontal = self.distance * self.pitch.cos();
        Point3::new(
            self.target.x + horizontal * self.yaw.sin(),
            self.target.y + self.distance * self.pitch.sin(),
            self.target.z + horizontal * self.yaw.cos(),
        )
    }
}

#[derive(Clone, Debug, Default)]
struct ScenePreview {
    models: Vec<Entity>,
    lights: Vec<Entity>,
    camera: Option<Entity>,
}

/// Per-frame scene editor state.
#[derive(Clone, Debug)]
pub struct SceneEditorState {
    pub document: Option<DocumentId>,
    preview: ScenePreview,
    preview_revision: u64,
    force_preview: bool,
    outliner_revision: u64,
    outliner_selection: Option<String>,
    outliner_map: Vec<String>,
    inspector_signature: String,
    inspector_kinds: HashMap<String, PropertyKind>,
    diagnostics_signature: String,
    orbit: OrbitCamera,
    orbit_drag: Option<UiPoint>,
    status: String,
    last_modified: Option<SystemTime>,
}

impl Default for SceneEditorState {
    fn default() -> Self {
        Self {
            document: None,
            preview: ScenePreview::default(),
            preview_revision: u64::MAX,
            force_preview: false,
            outliner_revision: u64::MAX,
            outliner_selection: None,
            outliner_map: Vec::new(),
            inspector_signature: String::new(),
            inspector_kinds: HashMap::new(),
            diagnostics_signature: String::new(),
            orbit: OrbitCamera::default(),
            orbit_drag: None,
            status: "Ready".to_string(),
            last_modified: None,
        }
    }
}

/// Module hosting the scene editor.
pub struct SceneEditorModule {
    settings: SceneEditorSettings,
}

impl SceneEditorModule {
    pub fn new(settings: SceneEditorSettings) -> Self {
        Self { settings }
    }
}

impl Module for SceneEditorModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn ignit_ecs::System>> {
        ignit_ui::init(ecs);
        let (document, status) = match self.settings.document_path.as_deref() {
            Some(path) if path_exists(path) => match SceneEditorDocument::load(path) {
                Ok(document) => (document, format!("Opened {path}")),
                Err(error) => (
                    starter_document(self.settings.starter.as_deref()),
                    format!("Could not open {path}: {error}. Using starter scene."),
                ),
            },
            Some(path) => (
                starter_document(self.settings.starter.as_deref()),
                format!("New document at {path}"),
            ),
            None => (
                starter_document(self.settings.starter.as_deref()),
                "Starter scene".to_string(),
            ),
        };
        let mut shell = EditorShell::new();
        let document_id =
            shell.open_document(Box::new(document), self.settings.document_path.clone());
        shell.set_project(EditorProject::new(self.settings.title.clone(), "."));
        shell.sync_project_documents();
        if self.settings.document_path.is_some() {
            shell.push_diagnostic(ignit_editor::Diagnostic::info(status.clone()));
        }
        ecs.insert_resource(shell);

        if let Some(mut dock) = ecs.get_resource_mut::<UiDockState>() {
            dock.enabled = true;
            dock.layout = default_layout();
            dock.host = Some(ROOT.into());
            dock.top_inset = 44.0;
            dock.persist_path = self.settings.layout_path.clone();
            if let Some(path) = &self.settings.layout_path {
                dock.restore(path);
            }
        }

        let root = build_root(
            self.settings.view_width.max(1.0),
            self.settings.view_height.max(1.0),
        );
        UiBuilder::new()
            .root(root)
            .build(ecs)
            .expect("scene editor chrome should build");

        let last_modified = self
            .settings
            .document_path
            .as_deref()
            .and_then(|path| fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok());
        ecs.insert_resource(SceneEditorState {
            document: Some(document_id),
            status,
            last_modified,
            ..Default::default()
        });
        Vec::new()
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(SceneEditorSystem)]
    }
}

struct SceneEditorSystem;

impl UiSystem for SceneEditorSystem {
    fn name(&self) -> &str {
        "ignit-scene-editor"
    }

    fn run(&mut self, world: &mut World) {
        let input = world
            .get_resource::<UiFrameInput>()
            .map(|input| input.0.clone())
            .or_else(|| {
                world
                    .get_resource::<UiInputState>()
                    .map(|input| (*input).clone())
            })
            .unwrap_or_default();
        let events: Vec<UiEvent> = world
            .get_resource::<ignit_ecs::Events<UiEvent>>()
            .map(|events| events.read().cloned().collect())
            .unwrap_or_default();
        let mut state = world
            .get_resource::<SceneEditorState>()
            .map(|state| (*state).clone())
            .unwrap_or_default();

        handle_shortcuts(world, &mut state, &input);
        handle_events(world, &mut state, &events);
        check_hot_reload(world, &mut state);
        handle_viewport(world, &mut state, &input);
        refresh_preview(world, &mut state);
        update_camera_transform(world, &state);
        rebuild_outliner(world, &mut state);
        rebuild_inspector(world, &mut state);
        rebuild_diagnostics(world, &mut state);
        update_selection_marker(world, &state);
        update_toolbar(world, &state);

        if input.primary_released {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.commit_pending("Edit");
            }
            state.inspector_signature.clear();
            rebuild_inspector(world, &mut state);
        }
        world.insert_resource(state);
    }
}

fn default_layout() -> UiDockLayout {
    UiDockLayout::new(UiDockNode::split_with(
        UiDockAxis::Horizontal,
        0.2,
        UiDockNode::tabs([OUTLINER]),
        UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.78,
            UiDockNode::split_with(
                UiDockAxis::Vertical,
                0.75,
                UiDockNode::viewport(),
                UiDockNode::tabs([DIAGNOSTICS]),
            ),
            UiDockNode::tabs([INSPECTOR]),
        ),
    ))
}

fn build_root(view_width: f32, view_height: f32) -> UiDocumentNode {
    let topbar = UiDocumentNode::new(TOPBAR)
        .layout(
            UiLayout::row()
                .width_full()
                .height(44.0)
                .padding(6.0)
                .gap(6.0)
                .align_items(ignit_ui::UiAlign::Center)
                .absolute()
                .inset(UiEdges {
                    left: ignit_ui::UiDimension::Length(0.0),
                    right: ignit_ui::UiDimension::Auto,
                    top: ignit_ui::UiDimension::Length(0.0),
                    bottom: ignit_ui::UiDimension::Auto,
                }),
        )
        .style(UiStyle::default().class("panel"))
        .child(chrome::button("scene_save", "Save"))
        .child(chrome::button("scene_undo", "Undo"))
        .child(chrome::button("scene_redo", "Redo"))
        .child(chrome::button("scene_add", "+ Entity"))
        .child(chrome::button("scene_delete", "Delete"))
        .child(chrome::button("scene_up", "Up"))
        .child(chrome::button("scene_down", "Down"))
        .child(chrome::button("scene_duplicate", "Duplicate"))
        .child(
            UiDocumentNode::new(STATUS)
                .text("Ready")
                .layout(
                    UiLayout::row()
                        .grow()
                        .height(24.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        );

    let outliner_body = UiDocumentNode::new(OUTLINER_BODY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(
            UiDocumentNode::new(OUTLINER_LIST)
                .layout(UiLayout::column().width_full().gap(0.0).shrink(0.0)),
        );
    let inspector_body = UiDocumentNode::new(INSPECTOR_BODY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .child(
            UiDocumentNode::new(INSPECTOR_LIST)
                .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
        );
    let diagnostics_body = UiDocumentNode::new(DIAGNOSTICS_BODY)
        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0))
        .child(
            UiDocumentNode::new(DIAGNOSTICS_LIST)
                .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
        );
    let marker = UiDocumentNode::new(SELECTION_MARKER)
        .layout(
            UiLayout::default()
                .absolute()
                .inset(UiEdges {
                    left: ignit_ui::UiDimension::Length(0.0),
                    right: ignit_ui::UiDimension::Auto,
                    top: ignit_ui::UiDimension::Length(0.0),
                    bottom: ignit_ui::UiDimension::Auto,
                })
                .size(18.0, 18.0),
        )
        .style(UiStyle {
            visible: Some(false),
            border: Some(ignit_ui::UiBorder {
                width: 2.0,
                color: UiColor::token("accent"),
            }),
            ..Default::default()
        });

    let mut root = UiDocumentNode::new(ROOT)
        .layout(
            UiLayout::row()
                .width(view_width.max(1.0))
                .height(view_height.max(1.0)),
        )
        .style(UiStyle::default())
        .child(marker)
        .child(topbar)
        .child(chrome::panel(
            OUTLINER,
            "Outliner",
            OUTLINER_BODY,
            outliner_body,
            320.0,
            420.0,
        ))
        .child(chrome::panel(
            INSPECTOR,
            "Inspector",
            INSPECTOR_BODY,
            inspector_body,
            340.0,
            520.0,
        ))
        .child(chrome::panel(
            DIAGNOSTICS,
            "Diagnostics",
            DIAGNOSTICS_BODY,
            diagnostics_body,
            640.0,
            220.0,
        ));
    root.view = Some(UiView {
        size: UiSize::new(view_width.max(1.0), view_height.max(1.0)),
        order: 10,
        ..Default::default()
    });
    root
}

fn starter_document(source: Option<&str>) -> SceneEditorDocument {
    if let Some(source) = source
        && let Ok(document) = SceneEditorDocument::from_ron(source)
    {
        return document;
    }
    let mut scene = SceneBuilder::new();
    scene.add_material(
        "floor",
        ignit_procgeo::scene::SceneMaterial::Color {
            albedo: [0.24, 0.25, 0.3, 1.0],
            metallic: 0.0,
            roughness: 0.9,
        },
    );
    scene.add_material(
        "accent",
        ignit_procgeo::scene::SceneMaterial::Color {
            albedo: [0.25, 0.62, 0.92, 1.0],
            metallic: 0.0,
            roughness: 0.35,
        },
    );
    scene.add_entity(EntityDescriptor {
        id: Some("floor".into()),
        label: Some("Floor".into()),
        shape: SceneShape::Plane {
            size: [12.0, 12.0],
            subdivisions: 2,
        },
        material: "floor".into(),
        transform: ignit_procgeo::scene::TransformDef::default(),
    });
    scene.add_entity(EntityDescriptor {
        id: Some("cube".into()),
        label: Some("Cube".into()),
        shape: SceneShape::Box {
            size: [1.2, 1.2, 1.2],
        },
        material: "accent".into(),
        transform: ignit_procgeo::scene::TransformDef {
            position: [0.0, 0.6, 0.0],
            ..Default::default()
        },
    });
    scene.lights.push(ignit_procgeo::scene::SceneLight {
        id: Some("key".into()),
        label: Some("Key light".into()),
        kind: ignit_procgeo::scene::SceneLightKind::Directional,
        color: [1.0, 0.95, 0.85],
        intensity: 2.0,
        position: [0.0, 6.0, 3.0],
        direction: [-0.4, -1.0, -0.3],
        range: 30.0,
        ..Default::default()
    });
    scene.camera = Some(ignit_procgeo::scene::SceneCamera {
        id: Some("camera".into()),
        label: Some("Main camera".into()),
        position: [5.0, 3.0, 6.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        fovy_degrees: 45.0,
        near: 0.1,
        far: 500.0,
    });
    scene.environment = Some(ignit_procgeo::scene::SceneEnvironment::default());
    SceneEditorDocument::new(scene)
}

fn path_exists(path: &str) -> bool {
    Path::new(path).exists()
        || ignit_file_manager::FileManager::global().is_ok_and(|manager| manager.asset_exists(path))
}

// ---------------------------------------------------------------------------
// Events and input
// ---------------------------------------------------------------------------

fn handle_shortcuts(world: &mut World, state: &mut SceneEditorState, input: &UiInputState) {
    let ctrl = input.modifiers.ctrl;
    if ctrl
        && (input.key_pressed(UiKey::Character('s')) || input.key_pressed(UiKey::Character('S')))
    {
        save_document(world, state);
    }
    if ctrl
        && (input.key_pressed(UiKey::Character('z')) || input.key_pressed(UiKey::Character('Z')))
    {
        if input.modifiers.shift {
            redo(world, state);
        } else {
            undo(world, state);
        }
    }
    if ctrl
        && (input.key_pressed(UiKey::Character('y')) || input.key_pressed(UiKey::Character('Y')))
    {
        redo(world, state);
    }
    if (input.key_pressed(UiKey::Delete) || input.key_pressed(UiKey::Backspace))
        && !world
            .get_resource::<ignit_ui::UiInputCapture>()
            .is_some_and(|capture| capture.text)
    {
        run_command(world, state, EditorCommand::RemoveSelection);
    }
}

fn handle_events(world: &mut World, state: &mut SceneEditorState, events: &[UiEvent]) {
    let mut selection = None;
    let mut toolbar = Vec::new();
    let mut properties = Vec::new();
    for event in events {
        match event {
            UiEvent::Click { id, .. } => {
                let id = id.as_str();
                if let Some(index) = id.strip_prefix("scene_outliner_") {
                    if let Ok(index) = index.parse::<usize>()
                        && let Some(node) = state.outliner_map.get(index)
                    {
                        selection = Some(node.clone());
                    }
                } else if id.starts_with("scene_") {
                    toolbar.push(id.to_string());
                }
            }
            UiEvent::ValueChanged { id, value, .. } | UiEvent::Submit { id, value, .. } => {
                if let Some(property) = id.as_str().strip_prefix("scene_inspector_") {
                    properties.push((property.to_string(), value.clone()));
                }
            }
            _ => {}
        }
    }
    if let Some(node) = selection {
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Select");
            shell.select_one(node.clone());
            state.status = format!("Selected {node}");
        }
        state.inspector_signature.clear();
    }
    for (property, raw) in properties {
        let Some(kind) = state.inspector_kinds.get(&property).cloned() else {
            continue;
        };
        match parse_property(&kind, &raw) {
            Ok(value) => {
                let result = world
                    .get_resource_mut::<EditorShell>()
                    .map(|mut shell| shell.set_property_live(&property, value))
                    .unwrap_or_else(|| Err("editor shell missing".to_string()));
                if let Err(error) = result {
                    state.status = error;
                }
            }
            Err(error) => state.status = error,
        }
    }
    for id in toolbar {
        handle_toolbar(world, state, &id);
    }
}

fn handle_toolbar(world: &mut World, state: &mut SceneEditorState, id: &str) {
    match id {
        "scene_save" => save_document(world, state),
        "scene_undo" => undo(world, state),
        "scene_redo" => redo(world, state),
        "scene_add" => run_command(world, state, EditorCommand::AddItem),
        "scene_delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "scene_up" => run_command(world, state, EditorCommand::MoveUp),
        "scene_down" => run_command(world, state, EditorCommand::MoveDown),
        "scene_duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        _ => {}
    }
}

fn run_command(world: &mut World, state: &mut SceneEditorState, command: EditorCommand) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.run_command(command))
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(()) => format!("{command:?}"),
        Err(error) => error,
    };
    state.force_preview = true;
}

fn save_document(world: &mut World, state: &mut SceneEditorState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.save_active())
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(_) => "Saved".to_string(),
        Err(error) => error,
    };
    rebuild_diagnostics(world, state);
}

fn undo(world: &mut World, state: &mut SceneEditorState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.undo())
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(Some(label)) => format!("Undo: {label}"),
        Ok(None) => "Nothing to undo".to_string(),
        Err(error) => error,
    };
    state.force_preview = true;
    state.inspector_signature.clear();
}

fn redo(world: &mut World, state: &mut SceneEditorState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.redo())
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(Some(label)) => format!("Redo: {label}"),
        Ok(None) => "Nothing to redo".to_string(),
        Err(error) => error,
    };
    state.force_preview = true;
    state.inspector_signature.clear();
}

// ---------------------------------------------------------------------------
// Viewport
// ---------------------------------------------------------------------------

fn handle_viewport(world: &mut World, state: &mut SceneEditorState, input: &UiInputState) {
    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap_or_default()
        .rect()
        .unwrap_or_default();
    if !viewport.contains(input.pointer) {
        return;
    }
    if input.wheel.y.abs() > 0.01 {
        state.orbit.distance =
            (state.orbit.distance * if input.wheel.y > 0.0 { 0.9 } else { 1.1 }).clamp(0.5, 200.0);
    }
    if input.primary_pressed && input.modifiers.alt {
        state.orbit_drag = Some(input.pointer);
    }
    if input.primary_pressed && !input.modifiers.alt {
        if let Some(id) = pick_entity(world, &viewport, input.pointer) {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.select_one(id.clone());
            }
            state.inspector_signature.clear();
            state.status = format!("Selected {id}");
        } else if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.select(Selection::none());
        }
    }
    if let Some(start) = state.orbit_drag
        && input.primary_down
    {
        let dx = input.pointer.x - start.x;
        let dy = input.pointer.y - start.y;
        state.orbit.yaw = (state.orbit.yaw - dx * 0.01) % std::f32::consts::TAU;
        state.orbit.pitch = (state.orbit.pitch - dy * 0.01).clamp(-1.4, 1.4);
        state.orbit_drag = Some(input.pointer);
    }
    if input.primary_released {
        state.orbit_drag = None;
    }
}

fn pick_entity(world: &World, viewport: &UiRect, pointer: UiPoint) -> Option<String> {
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
        let offset = position - origin;
        let along = offset.dot(direction);
        if along < 0.0 {
            continue;
        }
        let closest = origin + direction * along;
        let radius = shape_radius(&entity.shape)
            * entity
                .transform
                .scale
                .iter()
                .copied()
                .fold(1.0_f32, f32::max)
                .max(0.1);
        if (closest - position).magnitude() <= radius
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
    best.map(|(_, id)| id)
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
        SceneShape::Grid { width, depth, .. } => (*width).max(*depth) * 0.5,
    }
}

fn update_selection_marker(world: &mut World, state: &SceneEditorState) {
    let Some(handle) = UiHandle::find(world, &ignit_ui::UiId::from(SELECTION_MARKER)) else {
        return;
    };
    let Some((selection, position)) = selected_position(world) else {
        set_marker_visible(world, &handle, false);
        return;
    };
    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap_or_default()
        .rect()
        .unwrap_or_default();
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
    let x = viewport.x + (ndc.x * 0.5 + 0.5) * viewport.width;
    let y = viewport.y + (0.5 - ndc.y * 0.5) * viewport.height;
    let target = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: ignit_ui::UiDimension::Length(x - 9.0),
            right: ignit_ui::UiDimension::Auto,
            top: ignit_ui::UiDimension::Length(y - 9.0),
            bottom: ignit_ui::UiDimension::Auto,
        })
        .size(18.0, 18.0);
    handle.set_layout(world, target);
    set_marker_visible(world, &handle, true);
    let _ = selection;
    let _ = state;
}

fn selected_position(world: &World) -> Option<(String, Point3<f32>)> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    let id = shell.selection().primary()?.to_string();
    if let Some(index) = document.selected_entity() {
        let entity = document.entity(index)?;
        return Some((
            id,
            Point3::new(
                entity.transform.position[0],
                entity.transform.position[1],
                entity.transform.position[2],
            ),
        ));
    }
    if let Some(index) = document.selected_light() {
        let light = &document.scene().lights[index];
        return Some((
            id,
            Point3::new(light.position[0], light.position[1], light.position[2]),
        ));
    }
    None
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

// ---------------------------------------------------------------------------
// Preview
// ---------------------------------------------------------------------------

fn refresh_preview(world: &mut World, state: &mut SceneEditorState) {
    let preview = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        shell
            .active_document()
            .and_then(|document| document.as_any().downcast_ref::<SceneEditorDocument>())
            .map(|document| (document.scene().clone(), document.state_revision()))
    };
    let Some((scene, revision)) = preview else {
        despawn_preview(world, state);
        return;
    };
    if revision == state.preview_revision && !state.force_preview {
        return;
    }
    despawn_preview(world, state);
    state.preview_revision = revision;
    state.force_preview = false;

    let built = scene.build();
    for (entity, (mesh, material, transform)) in scene.entities.iter().zip(built) {
        let world_entity = world.spawn_entity();
        let label = entity
            .label
            .clone()
            .or_else(|| entity.id.clone())
            .unwrap_or_else(|| "scene entity".to_string());
        let _ = world.attach_component(
            &world_entity,
            ModelDescriptor {
                label,
                mesh: std::sync::Arc::new(mesh),
                materials: vec![material],
            },
        );
        let mut instances = ModelInstances::new();
        instances.add_instance(transform);
        let _ = world.attach_component(&world_entity, instances);
        let _ = world.attach_component(&world_entity, ModelDirty(true));
        state.preview.models.push(world_entity);
    }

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
                direction: Vector3::new(light.direction[0], light.direction[1], light.direction[2])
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
        state.preview.lights.push(entity);
    }

    let camera_position = state.orbit.position();
    let direction = (state.orbit.target - camera_position).normalize();
    let rotation = cgmath::Quaternion::from_arc(-Vector3::unit_z(), direction, None);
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
    world.insert_resource(ActiveCamera(camera));
    state.preview.camera = Some(camera);
}

fn update_camera_transform(world: &mut World, state: &SceneEditorState) {
    let Some(entity) = state.preview.camera else {
        return;
    };
    let position = state.orbit.position();
    let direction = (state.orbit.target - position).normalize();
    let rotation = cgmath::Quaternion::from_arc(-Vector3::unit_z(), direction, None);
    let _ = world.attach_component(&entity, Position(position));
    let _ = world.attach_component(&entity, Rotation(rotation));
}

fn despawn_preview(world: &mut World, state: &mut SceneEditorState) {
    for entity in state
        .preview
        .models
        .drain(..)
        .chain(state.preview.lights.drain(..))
        .chain(state.preview.camera.take())
    {
        world.despawn_entity(&entity);
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn rebuild_outliner(world: &mut World, state: &mut SceneEditorState) {
    let (revision, selection, rows) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        let revision = shell
            .active_document()
            .map(|document| document.state_revision())
            .unwrap_or(0);
        let selection = shell.selection().primary().map(str::to_string);
        (revision, selection, shell.outliner())
    };
    if revision == state.outliner_revision && selection == state.outliner_selection {
        return;
    }
    state.outliner_revision = revision;
    state.outliner_selection = selection.clone();
    state.outliner_map = rows.iter().map(|row| row.id.clone()).collect();
    let Some(list) = ui_entity(world, OUTLINER_LIST) else {
        return;
    };
    clear_children(world, list);
    for (index, row) in rows.iter().enumerate() {
        let node = chrome::outliner_row(
            format!("scene_outliner_{index}"),
            &row.label,
            row.depth,
            &row.ancestors_last,
            row.is_last,
            row.has_children,
            selection.as_deref() == Some(row.id.as_str()),
        );
        ignit_ui::spawn_subtree(world, &node, list);
    }
}

fn rebuild_inspector(world: &mut World, state: &mut SceneEditorState) {
    let (selection, properties) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        (shell.selection(), shell.properties())
    };
    let signature = format!(
        "{}|{}",
        selection.primary().unwrap_or(""),
        properties
            .iter()
            .map(|property| property.id.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    if signature == state.inspector_signature {
        return;
    }
    state.inspector_signature = signature;
    state.inspector_kinds.clear();
    let Some(list) = ui_entity(world, INSPECTOR_LIST) else {
        return;
    };
    clear_children(world, list);
    let mut group = String::new();
    for property in properties {
        if property.group != group {
            group = property.group.clone();
            let header = chrome::section(
                group.clone(),
                format!("scene_inspector_group_{}", chrome::widget_safe(&group)),
            );
            ignit_ui::spawn_subtree(world, &header, list);
        }
        state
            .inspector_kinds
            .insert(property.id.clone(), property.kind.clone());
        let input = inspector_input(&property);
        let row = chrome::property_row(
            format!("scene_inspector_row_{}", chrome::widget_safe(&property.id)),
            property.label.clone(),
            input,
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
}

fn inspector_input(property: &PropertyDescriptor) -> UiDocumentNode {
    let id = format!("scene_inspector_{}", property.id);
    match &property.kind {
        PropertyKind::Text => {
            chrome::text_field(id, property.value.text().unwrap_or_default(), false, 190.0)
        }
        PropertyKind::Bool => chrome::checkbox(id, property.value.bool().unwrap_or(false), 24.0),
        PropertyKind::Number { .. } | PropertyKind::Integer { .. } => chrome::text_field(
            id,
            format_number(property.value.number().unwrap_or(0.0)),
            true,
            190.0,
        ),
        PropertyKind::Color => {
            let color = property.value.color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
            chrome::text_field(id, format_hex(color), false, 130.0)
        }
        PropertyKind::Choice { options } => {
            let selected = property
                .value
                .text()
                .and_then(|value| options.iter().position(|option| option == value))
                .unwrap_or(0);
            chrome::dropdown(id, options.clone(), selected, 190.0)
        }
        PropertyKind::Vector2 => chrome::text_field(
            id,
            property
                .value
                .vector2()
                .map(|value| format!("{}, {}", value[0], value[1]))
                .unwrap_or_default(),
            false,
            190.0,
        ),
    }
}

fn rebuild_diagnostics(world: &mut World, state: &mut SceneEditorState) {
    let diagnostics = world
        .get_resource::<EditorShell>()
        .map(|shell| shell.diagnostics())
        .unwrap_or_default();
    let signature = format!(
        "{}|{}",
        state.status,
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>()
            .join("|")
    );
    if signature == state.diagnostics_signature {
        return;
    }
    state.diagnostics_signature = signature;
    let Some(list) = ui_entity(world, DIAGNOSTICS_LIST) else {
        return;
    };
    clear_children(world, list);
    if diagnostics.is_empty() {
        let row = chrome::list_row("scene_diagnostics_ok", "No diagnostics", false);
        ignit_ui::spawn_subtree(world, &row, list);
        return;
    }
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        let color = match diagnostic.severity {
            DiagnosticSeverity::Error => "danger",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "text_muted",
        };
        let node = UiDocumentNode::new(format!("scene_diagnostics_line_{index}"))
            .layout(
                UiLayout::row()
                    .width_full()
                    .height(22.0)
                    .padding(4.0)
                    .shrink(0.0),
            )
            .text(diagnostic.message.clone())
            .style(UiStyle::default().padding_text(UiTextStyle {
                size: 12.0,
                color: UiColor::token(color),
                ..Default::default()
            }));
        ignit_ui::spawn_subtree(world, &node, list);
    }
}

fn update_toolbar(world: &mut World, state: &SceneEditorState) {
    let (title, dirty, undo, redo) = world
        .get_resource::<EditorShell>()
        .map(|shell| {
            (
                shell
                    .active_document()
                    .map(|document| document.title())
                    .unwrap_or_else(|| "No document".to_string()),
                shell
                    .active_document()
                    .is_some_and(|document| document.is_dirty()),
                shell.undo_label().unwrap_or("nothing").to_string(),
                shell.redo_label().unwrap_or("nothing").to_string(),
            )
        })
        .unwrap_or_else(|| {
            (
                "No document".into(),
                false,
                "nothing".into(),
                "nothing".into(),
            )
        });
    let text = format!(
        "{} {} · undo: {} · redo: {} · {}",
        title,
        if dirty { "●" } else { "" },
        undo,
        redo,
        state.status
    );
    set_label(world, STATUS, &text);
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn ui_entity(world: &World, id: &str) -> Option<Entity> {
    world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id.into()))
}

fn clear_children(world: &mut World, parent: Entity) {
    let children = world
        .get_component_store::<ignit_ui::UiNode>()
        .and_then(|store| {
            store
                .get_component(parent.index)
                .map(|node| node.children.clone())
        })
        .unwrap_or_default();
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiNode>()
        && let Some(node) = store.get_mut_store().get_component_mut(parent.index)
    {
        node.children.clear();
    }
    for child in children {
        ignit_ui::despawn_subtree(world, child);
    }
}

fn set_label(world: &mut World, id: &str, value: &str) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let current = world
        .get_component_store::<ignit_ui::UiText>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|text| text.value.clone())
        })
        .unwrap_or_default();
    if current == value {
        return;
    }
    let _ = world.attach_component(&entity, ignit_ui::UiText::new(value));
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(current) = store.get_mut_store().get_component_mut(entity.index)
    {
        *current |= UiDirty::TEXT | UiDirty::LAYOUT;
    }
}

fn parse_property(kind: &PropertyKind, raw: &str) -> Result<PropertyValue, String> {
    match kind {
        PropertyKind::Text => Ok(PropertyValue::Text(raw.to_string())),
        PropertyKind::Bool => Ok(PropertyValue::Bool(raw.eq_ignore_ascii_case("true"))),
        PropertyKind::Number { .. } => raw
            .trim()
            .parse::<f64>()
            .map(PropertyValue::Number)
            .map_err(|error| error.to_string()),
        PropertyKind::Integer { .. } => raw
            .trim()
            .parse::<i64>()
            .map(PropertyValue::Integer)
            .map_err(|error| error.to_string()),
        PropertyKind::Color => parse_hex(raw)
            .map(PropertyValue::Color)
            .ok_or_else(|| format!("invalid colour '{raw}'")),
        PropertyKind::Choice { options } => {
            if let Ok(index) = raw.parse::<usize>()
                && let Some(option) = options.get(index)
            {
                return Ok(PropertyValue::Choice(option.clone()));
            }
            Ok(PropertyValue::Choice(raw.to_string()))
        }
        PropertyKind::Vector2 => {
            let values: Vec<f32> = raw
                .split(',')
                .filter_map(|value| value.trim().parse::<f32>().ok())
                .collect();
            if values.len() != 2 {
                return Err("expected x, y".to_string());
            }
            Ok(PropertyValue::Vector2([values[0], values[1]]))
        }
    }
}

fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 1.0e-4 {
        format!("{value:.0}")
    } else {
        format!("{value:.3}")
    }
}

fn format_hex(color: [f32; 4]) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        channel(color[0]),
        channel(color[1]),
        channel(color[2]),
        channel(color[3])
    )
}

fn parse_hex(raw: &str) -> Option<[f32; 4]> {
    let raw = raw.trim().trim_start_matches('#');
    let (r, g, b, a) = match raw.len() {
        6 => (
            u8::from_str_radix(&raw[0..2], 16).ok()?,
            u8::from_str_radix(&raw[2..4], 16).ok()?,
            u8::from_str_radix(&raw[4..6], 16).ok()?,
            255,
        ),
        8 => (
            u8::from_str_radix(&raw[0..2], 16).ok()?,
            u8::from_str_radix(&raw[2..4], 16).ok()?,
            u8::from_str_radix(&raw[4..6], 16).ok()?,
            u8::from_str_radix(&raw[6..8], 16).ok()?,
        ),
        _ => return None,
    };
    Some([
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ])
}

fn check_hot_reload(world: &mut World, state: &mut SceneEditorState) {
    let Some(path) = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_id())
        .and_then(|id| {
            world
                .get_resource::<EditorShell>()
                .and_then(|shell| shell.document_path(id).map(str::to_string))
        })
    else {
        return;
    };
    let modified = fs::metadata(&path)
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    if modified == state.last_modified {
        return;
    }
    state.last_modified = modified;
    let dirty = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_document().map(|document| document.is_dirty()))
        .unwrap_or(false);
    if dirty {
        state.status = "Source changed on disk; save or discard local edits".to_string();
        return;
    }
    match SceneEditorDocument::load(&path) {
        Ok(document) => {
            let id = world
                .get_resource::<EditorShell>()
                .and_then(|shell| shell.active_id());
            if let Some(id) = id
                && let Some(mut shell) = world.get_resource_mut::<EditorShell>()
                && shell.replace_document(id, Box::new(document))
            {
                state.force_preview = true;
                state.status = format!("Hot reloaded {path}");
            }
        }
        Err(error) => state.status = format!("Hot reload failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_chrome_has_panels_and_a_centre_viewport() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let forest = world.get_resource::<UiForest>().unwrap();
        for id in [OUTLINER, INSPECTOR, DIAGNOSTICS] {
            assert!(forest.find(&id.into()).is_some(), "missing {id}");
        }
        let viewport = world.get_resource::<UiViewportRect>().unwrap();
        assert!(viewport.valid);
        assert!(viewport.width > 0.0);
        assert!(viewport.height > 0.0);
    }

    #[test]
    fn starter_scene_has_geometry_a_light_and_a_camera() {
        let document = starter_document(None);
        assert!(!document.scene().entities.is_empty());
        assert!(!document.scene().lights.is_empty());
        assert!(document.scene().camera.is_some());
    }
}
