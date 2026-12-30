//! Standalone scene editor module: docked chrome, 3D viewport, and preview.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use ignit_app::{Module, UiSystem};
use ignit_ecs::{Entity, World};
use ignit_editor::{
    DiagnosticSeverity, DocumentId, EditorCommand, EditorDocument, EditorProject, EditorShell,
    PropertyDescriptor, PropertyKind, PropertyValue, Selection,
};
use ignit_procgeo::scene::{EntityDescriptor, SceneBuilder, SceneShape};
use ignit_ui::{
    UiBuilder, UiColor, UiDirty, UiDockAxis, UiDockLayout, UiDockNode, UiDockState, UiDocumentNode,
    UiEdges, UiEvent, UiForest, UiFrameInput, UiInputState, UiKey, UiLayout, UiSize, UiStyle,
    UiTextStyle, UiView,
};
use ignit_ui_editor::{chrome, color_picker};

use crate::document::SceneEditorDocument;
use crate::viewport::{SceneViewport, ViewportPick};

const ROOT: &str = "scene_editor_root";
const TOPBAR: &str = "scene_topbar";
const OUTLINER: &str = "scene_outliner";
const INSPECTOR: &str = "scene_inspector";
const DIAGNOSTICS: &str = "scene_diagnostics";
const OUTLINER_BODY: &str = "scene_outliner_body";
const INSPECTOR_BODY: &str = "scene_inspector_body";
const DIAGNOSTICS_BODY: &str = "scene_diagnostics_body";
const OUTLINER_LIST: &str = "scene_outliner_list";
const OUTLINER_TOGGLE_PREFIX: &str = "scene_outliner_toggle_";
const INSPECTOR_LIST: &str = "scene_inspector_list";
const DIAGNOSTICS_LIST: &str = "scene_diagnostics_list";
const SELECTION_MARKER: &str = "scene_selection_marker";
const STATUS: &str = "scene_status";
const COLOR_PICKER_PREFIX: &str = "scene_color_picker";
const INSPECTOR_INPUT_PREFIX: &str = "scene_inspector_";

/// Configuration for the standalone scene editor.
#[derive(Clone, Debug)]
pub struct SceneEditorSettings {
    /// Project title shown in the editor shell.
    pub title: String,
    /// Scene document to open at startup; `None` starts with a starter scene
    /// that has no path.
    pub document_path: Option<String>,
    /// Dock layout file to restore and persist; `None` disables persistence.
    pub layout_path: Option<String>,
    /// Optional RON scene source used instead of the built-in starter scene
    /// when the document cannot be opened or no path is configured.
    pub starter: Option<String>,
    /// Initial UI view width in logical pixels.
    pub view_width: f32,
    /// Initial UI view height in logical pixels.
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
    /// Settings that open the scene at `path` with every other option at its
    /// default.
    pub fn with_document(path: impl Into<String>) -> Self {
        Self {
            document_path: Some(path.into()),
            ..Default::default()
        }
    }
}

/// Per-frame scene editor state.
#[derive(Clone, Debug)]
pub struct SceneEditorState {
    /// The open scene document in the editor shell, if one was opened.
    pub document: Option<DocumentId>,
    /// The live 3D viewport state, including preview entities and camera
    /// controls.
    pub viewport: SceneViewport,
    outliner_revision: u64,
    outliner_selection: Selection,
    outliner_anchor: Option<String>,
    outliner_map: Vec<String>,
    outliner_expanded: HashSet<String>,
    outliner_expanded_signature: String,
    inspector_signature: String,
    inspector_kinds: HashMap<String, PropertyKind>,
    color_picker: Option<color_picker::ColorPickerState>,
    diagnostics_signature: String,
    status: String,
    last_modified: Option<SystemTime>,
}

impl Default for SceneEditorState {
    fn default() -> Self {
        Self {
            document: None,
            viewport: SceneViewport::default(),
            outliner_revision: u64::MAX,
            outliner_selection: Selection::none(),
            outliner_anchor: None,
            outliner_map: Vec::new(),
            outliner_expanded: HashSet::new(),
            outliner_expanded_signature: String::new(),
            inspector_signature: String::new(),
            inspector_kinds: HashMap::new(),
            color_picker: None,
            diagnostics_signature: String::new(),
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
    /// Creates the module with the given editor settings.
    ///
    /// ```no_run
    /// use ignit_app::App;
    /// use ignit_scene_editor::{SceneEditorModule, SceneEditorSettings};
    ///
    /// let app = App::new().add_module(SceneEditorModule::new(
    ///     SceneEditorSettings::with_document("Assets/Scenes/scene_demo.ron"),
    /// ));
    /// # drop(app);
    /// ```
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
            dock.floating_viewport = true;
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
        color_picker::ensure_wheel_texture(ecs);
        crate::ensure_editor_marker_resources(ecs);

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

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn ignit_app::LayerRenderer>>,
    ) {
        crate::gizmo::register_scene_gizmo_overlay(ecs, layer_renderers);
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
        handle_events_with_modifiers(world, &mut state, &events, input.modifiers);
        color_picker::update_pointer(
            world,
            &mut state.color_picker,
            COLOR_PICKER_PREFIX,
            INSPECTOR_INPUT_PREFIX,
            &input,
        );
        check_hot_reload(world, &mut state);
        let mode = state.viewport.mode;
        let mut viewport_input = input.clone();
        if color_picker::contains_pointer(world, COLOR_PICKER_PREFIX, input.pointer) {
            viewport_input.primary_down = false;
            viewport_input.primary_pressed = false;
            viewport_input.primary_released = false;
            viewport_input.secondary_down = false;
            viewport_input.secondary_pressed = false;
            viewport_input.secondary_released = false;
            viewport_input.middle_down = false;
            viewport_input.middle_pressed = false;
            viewport_input.middle_released = false;
            viewport_input.wheel = ignit_ui::UiPoint::ZERO;
        }
        if let Some(pick) = state.viewport.handle_input(world, &viewport_input) {
            state.inspector_signature.clear();
            state.status = match pick {
                ViewportPick::Entity(id) => {
                    state.outliner_anchor = Some(id.clone());
                    let count = world
                        .get_resource::<EditorShell>()
                        .map(|shell| shell.selection().len())
                        .unwrap_or(1);
                    if count > 1 {
                        format!("Selected {count} objects ({id})")
                    } else {
                        format!("Selected {id}")
                    }
                }
                ViewportPick::Empty => {
                    state.outliner_anchor = None;
                    "Cleared selection".to_string()
                }
            };
        }
        if state.viewport.mode != mode {
            state.status = camera_mode_status(&state);
        }
        refresh_preview(world, &mut state);
        state.viewport.update_camera(world);
        rebuild_outliner(world, &mut state);
        rebuild_inspector(world, &mut state);
        rebuild_diagnostics(world, &mut state);
        state.viewport.update_marker(world, SELECTION_MARKER);
        update_toolbar(world, &state);

        if input.primary_released
            && let Some(mut shell) = world.get_resource_mut::<EditorShell>()
        {
            shell.commit_pending("Edit");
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
        .child(chrome::button("scene_viewport", "Viewport"))
        .child(chrome::button("scene_undo", "Undo"))
        .child(chrome::button("scene_redo", "Redo"))
        .child(chrome::button("scene_add", "+ Entity"))
        .child(chrome::button("scene_add_group", "+ Group"))
        .child(chrome::button("scene_delete", "Delete"))
        .child(chrome::button("scene_up", "Up"))
        .child(chrome::button("scene_down", "Down"))
        .child(chrome::button("scene_duplicate", "Duplicate"))
        .child(chrome::button("scene_fly", "Fly"))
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
        .layout(UiLayout::row().width_full().height_full())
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
        ))
        .child(color_picker::panel(COLOR_PICKER_PREFIX, [1.0; 4]));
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
        physics: None,
        id: Some("floor".into()),
        label: Some("Floor".into()),
        shape: SceneShape::Plane {
            size: [12.0, 12.0],
            subdivisions: 2,
        },
        material: "floor".into(),
        transform: ignit_procgeo::scene::TransformDef::default(),
        material_override: None,
    });
    scene.add_entity(EntityDescriptor {
        physics: None,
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
        material_override: None,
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
    let text_input = world
        .get_resource::<ignit_ui::UiInputCapture>()
        .is_some_and(|capture| capture.text);
    if !text_input
        && (input.key_pressed(UiKey::Character('f')) || input.key_pressed(UiKey::Character('F')))
        && state.viewport.focus_selection(world)
    {
        state.status = "Focused selection".to_string();
    }
}

#[cfg(test)]
fn handle_events(world: &mut World, state: &mut SceneEditorState, events: &[UiEvent]) {
    handle_events_with_modifiers(world, state, events, ignit_ui::UiModifiers::default());
}

fn handle_events_with_modifiers(
    world: &mut World,
    state: &mut SceneEditorState,
    events: &[UiEvent],
    modifiers: ignit_ui::UiModifiers,
) {
    let mut selection = None;
    let mut toolbar = Vec::new();
    let mut properties = Vec::new();
    let mut picker_clicked: Option<String> = None;
    let mut picker_close = false;
    let mut picker_clicks: Vec<String> = Vec::new();
    let mut picker_events: Vec<(String, String)> = Vec::new();
    for event in events {
        match event {
            UiEvent::Click { id, .. } => {
                let id = id.as_str();
                if color_picker::is_swatch(id) {
                    picker_clicked = Some(id.to_string());
                } else if color_picker::is_close(COLOR_PICKER_PREFIX, id) {
                    picker_close = true;
                } else if id.starts_with(&format!("{COLOR_PICKER_PREFIX}_")) {
                    picker_clicks.push(id.to_string());
                } else if id.starts_with(OUTLINER_TOGGLE_PREFIX) {
                    toolbar.push(id.to_string());
                } else if let Some(index) = id.strip_prefix("scene_outliner_") {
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
                let id = id.as_str();
                if id.starts_with(&format!("{COLOR_PICKER_PREFIX}_")) {
                    picker_events.push((id.to_string(), value.clone()));
                } else if let Some(property) = id.strip_prefix(INSPECTOR_INPUT_PREFIX) {
                    properties.push((property.to_string(), value.clone()));
                }
            }
            _ => {}
        }
    }
    if let Some(node) = selection {
        let ctrl = modifiers.ctrl || modifiers.super_key;
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Select");
            let current = shell.selection();
            let next = if ctrl {
                let mut next = current;
                next.toggle(node.clone());
                next
            } else if modifiers.shift {
                let next = outliner_shift_selection(
                    &current,
                    &state.outliner_map,
                    &node,
                    state.outliner_anchor.as_deref(),
                );
                if state.outliner_anchor.is_none() {
                    state.outliner_anchor = Some(node.clone());
                }
                next
            } else {
                state.outliner_anchor = Some(node.clone());
                Selection::single(node.clone())
            };
            if ctrl {
                state.outliner_anchor = Some(node.clone());
            }
            shell.select(next);
            let count = shell.selection().len();
            let primary = shell
                .selection()
                .primary()
                .map(str::to_string)
                .unwrap_or_else(|| node.clone());
            if count > 1 {
                state.status = format!("Selected {count} objects ({primary})");
            } else if count == 1 {
                state.status = format!("Selected {primary}");
            } else {
                state.status = "Cleared selection".to_string();
            }
        }
        state.inspector_signature.clear();
    }
    if picker_close {
        color_picker::close(world, &mut state.color_picker, COLOR_PICKER_PREFIX);
    }
    if let Some(swatch) = picker_clicked {
        color_picker::open_from_swatch(
            world,
            &mut state.color_picker,
            COLOR_PICKER_PREFIX,
            ROOT,
            INSPECTOR_INPUT_PREFIX,
            &swatch,
        );
    }
    for click in picker_clicks {
        color_picker::handle_click(world, &mut state.color_picker, COLOR_PICKER_PREFIX, &click);
    }
    for (property, raw) in properties {
        let Some(kind) = state.inspector_kinds.get(&property).cloned() else {
            continue;
        };
        match parse_property(&kind, &raw) {
            Ok(value) => {
                let color = value.color();
                let result = world
                    .get_resource_mut::<EditorShell>()
                    .map(|mut shell| shell.set_property_live(&property, value))
                    .unwrap_or_else(|| Err("editor shell missing".to_string()));
                if let Err(error) = result {
                    state.status = error;
                }
                if let Some(color) = color {
                    color_picker::sync(
                        world,
                        &mut state.color_picker,
                        COLOR_PICKER_PREFIX,
                        INSPECTOR_INPUT_PREFIX,
                        &property,
                        color,
                    );
                }
            }
            Err(error) => state.status = error,
        }
    }
    for (id, raw) in picker_events {
        color_picker::handle_event(
            world,
            &mut state.color_picker,
            COLOR_PICKER_PREFIX,
            INSPECTOR_INPUT_PREFIX,
            &id,
            &raw,
        );
    }
    for id in toolbar {
        handle_toolbar(world, state, &id);
    }
}

fn toggle_viewport(world: &mut World, state: &mut SceneEditorState) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    dock.toggle_viewport();
    state.status = if dock.viewport_open() {
        "Viewport opened".to_string()
    } else {
        "Viewport closed".to_string()
    };
}

fn handle_toolbar(world: &mut World, state: &mut SceneEditorState, id: &str) {
    if let Some(index) = id
        .strip_prefix(OUTLINER_TOGGLE_PREFIX)
        .and_then(|index| index.parse::<usize>().ok())
    {
        if let Some(owner) = state.outliner_map.get(index).cloned() {
            let expanded = if state.outliner_expanded.remove(&owner) {
                false
            } else {
                state.outliner_expanded.insert(owner.clone());
                true
            };
            state.status = format!(
                "{} {owner} components",
                if expanded { "Expanded" } else { "Collapsed" }
            );
        }
        ignit_ui::blur(world);
        return;
    }
    match id {
        "scene_save" => save_document(world, state),
        "scene_viewport" => toggle_viewport(world, state),
        "scene_undo" => undo(world, state),
        "scene_redo" => redo(world, state),
        "scene_add" => run_command(world, state, EditorCommand::AddItem),
        "scene_add_group" => add_group(world, state),
        "scene_delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "scene_up" => run_command(world, state, EditorCommand::MoveUp),
        "scene_down" => run_command(world, state, EditorCommand::MoveDown),
        "scene_duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "scene_fly" => {
            state.viewport.toggle_camera_mode(world);
            state.status = camera_mode_status(state);
        }
        _ => {}
    }
}

/// Status line describing the active viewport camera mode.
fn camera_mode_status(state: &SceneEditorState) -> String {
    if state.viewport.is_flying() {
        "Free-flight camera · WASD/QE move · Shift boost · G or Esc to orbit".to_string()
    } else {
        "Orbit camera · G for free-flight".to_string()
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
}

fn add_group(world: &mut World, state: &mut SceneEditorState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            shell.begin_edit();
            let result = shell
                .active_document_mut()
                .ok_or_else(|| "no active document".to_string())
                .and_then(|document| {
                    let scene = document
                        .as_any_mut()
                        .downcast_mut::<SceneEditorDocument>()
                        .ok_or_else(|| "active document is not a scene".to_string())?;
                    scene.add_group(ignit_procgeo::scene::SceneGroup {
                        id: None,
                        label: Some("Group".to_string()),
                        transform: ignit_procgeo::scene::TransformDef::default(),
                    });
                    Ok(())
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending("Add group");
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(()) => "Add group".to_string(),
        Err(error) => error,
    };
    state.inspector_signature.clear();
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
    state.inspector_signature.clear();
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
    match preview {
        Some((scene, revision)) => state.viewport.sync(world, &scene, revision),
        None => state.viewport.clear(world),
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn outliner_expanded_signature(expanded: &HashSet<String>) -> String {
    let mut ids: Vec<&str> = expanded.iter().map(String::as_str).collect();
    ids.sort_unstable();
    ids.join("|")
}

fn outliner_shift_selection(
    current: &Selection,
    visible_ids: &[String],
    clicked: &str,
    anchor: Option<&str>,
) -> Selection {
    if let Some(anchor) = anchor {
        let mut unique = Vec::new();
        for id in visible_ids {
            if !unique.iter().any(|existing| existing == id) {
                unique.push(id.clone());
            }
        }
        if let (Some(start), Some(end)) = (
            unique.iter().position(|id| id == anchor),
            unique.iter().position(|id| id == clicked),
        ) {
            let (start, end) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            let mut range = Selection::multiple(unique[start..=end].iter().cloned());
            range.set_primary(Some(clicked.to_string()));
            return range;
        }
    }
    let mut next = current.clone();
    next.set_primary(Some(clicked.to_string()));
    next
}

fn rebuild_outliner(world: &mut World, state: &mut SceneEditorState) {
    let (revision, selection, base_rows, single_selection) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        let revision = shell
            .active_document()
            .map(|document| document.state_revision())
            .unwrap_or(0);
        let selection = shell.selection();
        let single_selection = selection.ids().len() == 1;
        (revision, selection, shell.outliner(), single_selection)
    };
    let selection_changed = selection != state.outliner_selection;
    if selection_changed
        && single_selection
        && let Some(primary) = selection.primary()
        && !state
            .viewport
            .object_component_names(world, primary)
            .is_empty()
    {
        state.outliner_expanded.insert(primary.to_string());
    }
    let expanded_signature = outliner_expanded_signature(&state.outliner_expanded);
    if revision == state.outliner_revision
        && selection == state.outliner_selection
        && expanded_signature == state.outliner_expanded_signature
    {
        return;
    }
    struct Row {
        owner_id: String,
        label: String,
        depth: usize,
        ancestors_last: Vec<bool>,
        is_last: bool,
        has_children: bool,
        expandable: bool,
        expanded: bool,
        component: bool,
    }
    let mut rows = Vec::new();
    for row in base_rows {
        let components = state.viewport.object_component_names(world, &row.id);
        let has_components = !components.is_empty();
        let expanded = state.outliner_expanded.contains(&row.id);
        rows.push(Row {
            owner_id: row.id.clone(),
            label: row.label.clone(),
            depth: row.depth,
            ancestors_last: row.ancestors_last.clone(),
            is_last: row.is_last,
            has_children: has_components || row.has_children,
            expandable: has_components,
            expanded,
            component: false,
        });
        if has_components && expanded {
            let mut ancestors_last = row.ancestors_last.clone();
            ancestors_last.push(row.is_last);
            let child_depth = row.depth + 1;
            for (index, component) in components.iter().enumerate() {
                rows.push(Row {
                    owner_id: row.id.clone(),
                    label: component.clone(),
                    depth: child_depth,
                    ancestors_last: ancestors_last.clone(),
                    is_last: index + 1 == components.len(),
                    has_children: false,
                    expandable: false,
                    expanded: false,
                    component: true,
                });
            }
        }
    }
    state.outliner_revision = revision;
    state.outliner_selection = selection.clone();
    state.outliner_expanded_signature = expanded_signature;
    state.outliner_map = rows.iter().map(|row| row.owner_id.clone()).collect();
    let Some(list) = ui_entity(world, OUTLINER_LIST) else {
        return;
    };
    clear_children(world, list);
    for (index, row) in rows.iter().enumerate() {
        let selected = !row.component && selection.contains(row.owner_id.as_str());
        let node = if row.expandable {
            chrome::expandable_outliner_row(
                format!("scene_outliner_{index}"),
                &row.label,
                row.depth,
                &row.ancestors_last,
                row.is_last,
                row.has_children,
                row.expanded,
                selected,
                format!("{OUTLINER_TOGGLE_PREFIX}{index}"),
            )
        } else {
            chrome::outliner_row(
                format!("scene_outliner_{index}"),
                &row.label,
                row.depth,
                &row.ancestors_last,
                row.is_last,
                row.has_children,
                selected,
            )
        };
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
    if state.color_picker.as_ref().is_some_and(|picker| {
        !properties
            .iter()
            .any(|property| property.id == picker.property)
    }) {
        color_picker::close(world, &mut state.color_picker, COLOR_PICKER_PREFIX);
    }
    let signature = format!(
        "{}|{}|{}",
        selection.ids().join(","),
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
    let id = format!("{INSPECTOR_INPUT_PREFIX}{}", property.id);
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
            color_picker::field(&id, color, 130.0)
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
    set_label(
        world,
        "scene_fly_label",
        if state.viewport.is_flying() {
            "Orbit"
        } else {
            "Fly"
        },
    );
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
                state.viewport.invalidate();
                state.status = format!("Hot reloaded {path}");
            }
        }
        Err(error) => state.status = format!("Hot reload failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ui::UiViewportRect;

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
    fn scene_outliner_expands_attached_components() {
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

        let document = starter_document(None);
        let scene = document.scene().clone();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(document), None);
        world.insert_resource(shell);
        let mut state = SceneEditorState::default();
        state.viewport.sync(&mut world, &scene, 1);
        rebuild_outliner(&mut world, &mut state);
        let base_len = state.outliner_map.len();
        let entity_index = state
            .outliner_map
            .iter()
            .position(|id| id == "cube")
            .or_else(|| {
                state
                    .outliner_map
                    .iter()
                    .position(|id| id.starts_with("entity"))
            })
            .expect("entity row");
        let owner = state.outliner_map[entity_index].clone();
        let toggle = format!("{OUTLINER_TOGGLE_PREFIX}{entity_index}");
        let entity = world.spawn_entity();
        let click = |id: String| UiEvent::Click {
            entity,
            id: id.into(),
        };
        handle_events(&mut world, &mut state, &[click(toggle.clone())]);
        rebuild_outliner(&mut world, &mut state);
        assert!(state.outliner_map.len() > base_len);
        assert_eq!(state.outliner_map[entity_index], owner);
        assert_eq!(state.outliner_map[entity_index + 1], owner);
        handle_events(&mut world, &mut state, &[click(toggle)]);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.len(), base_len);

        // Selecting the entity auto-expands its components, while a manual
        // collapse remains collapsed on later frames.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(ignit_editor::Selection::none());
        state.outliner_selection = Selection::none();
        handle_events(
            &mut world,
            &mut state,
            &[click(format!("scene_outliner_{entity_index}"))],
        );
        rebuild_outliner(&mut world, &mut state);
        assert!(state.outliner_map.len() > base_len);
        assert_eq!(state.outliner_map[entity_index], owner);
        let toggle = format!("{OUTLINER_TOGGLE_PREFIX}{entity_index}");
        handle_events(&mut world, &mut state, &[click(toggle)]);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.len(), base_len);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.len(), base_len);
    }

    #[test]
    fn scene_outliner_modifier_clicks_build_multi_selection_and_highlight_rows() {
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

        let document = starter_document(None);
        let scene = document.scene().clone();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(document), None);
        world.insert_resource(shell);
        let mut state = SceneEditorState::default();
        state.viewport.sync(&mut world, &scene, 1);
        rebuild_outliner(&mut world, &mut state);

        let row_index = |state: &SceneEditorState, id: &str| {
            state
                .outliner_map
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or_else(|| panic!("missing outliner row {id}"))
        };
        let entity = world.spawn_entity();
        let click = |index: usize| UiEvent::Click {
            entity,
            id: format!("scene_outliner_{index}").into(),
        };
        let shift = ignit_ui::UiModifiers {
            shift: true,
            ..Default::default()
        };
        let ctrl = ignit_ui::UiModifiers {
            ctrl: true,
            ..Default::default()
        };
        let selection = |world: &World| {
            let shell = world.get_resource::<EditorShell>().unwrap();
            (
                shell.selection().ids().to_vec(),
                shell.selection().primary().map(str::to_string),
            )
        };
        let row_background = |world: &World, index: usize| {
            let entity = ui_entity(world, &format!("scene_outliner_{index}")).expect("row");
            world.get_component_store::<UiStyle>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .and_then(|style| style.background.clone())
            })
        };

        let floor_row = row_index(&state, "floor");
        handle_events_with_modifiers(
            &mut world,
            &mut state,
            &[click(floor_row)],
            ignit_ui::UiModifiers::default(),
        );
        assert_eq!(
            selection(&world),
            (vec!["floor".to_string()], Some("floor".into()))
        );
        rebuild_outliner(&mut world, &mut state);

        let cube_row = row_index(&state, "cube");
        handle_events_with_modifiers(&mut world, &mut state, &[click(cube_row)], ctrl);
        assert_eq!(
            selection(&world),
            (
                vec!["floor".to_string(), "cube".to_string()],
                Some("cube".into())
            )
        );
        rebuild_outliner(&mut world, &mut state);
        let floor_index = row_index(&state, "floor");
        let cube_index = row_index(&state, "cube");
        let key_index = row_index(&state, "key");
        assert!(row_background(&world, floor_index).is_some());
        assert!(row_background(&world, cube_index).is_some());
        assert!(row_background(&world, key_index).is_none());
        // Expanded component rows belong to their owner but are not selected rows.
        let component_index = (floor_index + 1..cube_index)
            .next()
            .expect("component rows");
        assert_eq!(state.outliner_map[component_index], "floor");
        assert!(row_background(&world, component_index).is_none());

        // Ctrl-click toggles floor off again.
        let floor_row = row_index(&state, "floor");
        handle_events_with_modifiers(&mut world, &mut state, &[click(floor_row)], ctrl);
        assert_eq!(
            selection(&world),
            (vec!["cube".to_string()], Some("cube".into()))
        );
        rebuild_outliner(&mut world, &mut state);

        // Plain click resets the anchor, then Shift-click selects the range.
        let floor_row = row_index(&state, "floor");
        handle_events_with_modifiers(
            &mut world,
            &mut state,
            &[click(floor_row)],
            ignit_ui::UiModifiers::default(),
        );
        rebuild_outliner(&mut world, &mut state);
        let key_row = row_index(&state, "key");
        handle_events_with_modifiers(&mut world, &mut state, &[click(key_row)], shift);
        let (ids, primary) = selection(&world);
        assert_eq!(ids, vec!["floor", "cube", "key"]);
        assert_eq!(primary.as_deref(), Some("key"));

        // Normal click replaces the whole selection with one item.
        rebuild_outliner(&mut world, &mut state);
        let cube_row = row_index(&state, "cube");
        handle_events_with_modifiers(
            &mut world,
            &mut state,
            &[click(cube_row)],
            ignit_ui::UiModifiers::default(),
        );
        assert_eq!(
            selection(&world),
            (vec!["cube".to_string()], Some("cube".into()))
        );
    }

    #[test]
    fn color_picker_swatch_opens_and_edits_material_color() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_document(None)), None);
        let entity = shell.outliner().first().expect("starter floor").id.clone();
        shell.select_one(entity);
        world.insert_resource(shell);
        let mut state = SceneEditorState::default();
        rebuild_inspector(&mut world, &mut state);

        let input_id = format!("{INSPECTOR_INPUT_PREFIX}scene.material.albedo");
        let swatch = format!("{input_id}_swatch");
        assert!(ui_entity(&world, &swatch).is_some());
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: swatch.into(),
            }],
        );
        assert!(state.color_picker.is_some());
        let panel = ui_entity(&world, &color_picker::panel_id(COLOR_PICKER_PREFIX))
            .expect("color picker panel");
        let visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(panel.index)
                .and_then(|style| style.visible)
        });
        assert_eq!(visible, Some(true));

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::ValueChanged {
                entity: Entity::new(0, 0),
                id: format!("{COLOR_PICKER_PREFIX}_green").into(),
                value: "0.25".into(),
            }],
        );
        let color = world
            .get_resource::<EditorShell>()
            .unwrap()
            .properties()
            .into_iter()
            .find(|property| property.id == "scene.material.albedo")
            .and_then(|property| property.value.color())
            .expect("albedo color");
        assert!((color[1] - 0.25).abs() < 1.0e-6);

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: color_picker::close_id(COLOR_PICKER_PREFIX).into(),
            }],
        );
        assert!(state.color_picker.is_none());
    }

    #[test]
    fn starter_scene_has_geometry_a_light_and_a_camera() {
        let document = starter_document(None);
        assert!(!document.scene().entities.is_empty());
        assert!(!document.scene().lights.is_empty());
        assert!(document.scene().camera.is_some());
    }
}
