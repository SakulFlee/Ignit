//! Editor module: builds the chrome, preview, and per-frame editor systems.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

use cgmath::{Point3, Rad};
use ignit_app::{Module, UiSystem};
use ignit_ecs::{Entity, System, World};
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, CursorIcon, EnvironmentDescriptorResource, InputCapture,
    Position, Rotation, WindowScaleFactor, WindowSize,
};
use ignit_editor::{
    DevicePreset, Diagnostic, DiagnosticSeverity, DocumentId, EditorCommand, EditorDocument,
    EditorProject, EditorShell, PropertyDescriptor, PropertyKind, PropertyValue, Selection,
};
use ignit_serialization::DocumentFormat;
use ignit_ui::{
    FLOATING_VIEWPORT_BODY, UiBuilder, UiColor, UiDimension, UiDirty, UiDockState, UiDocument,
    UiDocumentNode, UiEvent, UiForest, UiHandle, UiId, UiInputCapture, UiInputState, UiKey,
    UiLayout, UiNode, UiPoint, UiRect, UiSize, UiStyle, UiText, UiTextStyle, UiThemes, UiView,
    UiViewportRect, UiWidget, UiWidgetSpec,
};
use ignit_world_environment::WorldEnvironmentDescriptor;

use crate::UiEditorPanels;
use crate::canvas::{CanvasDrag, near_resize_grip, preview_rect, preview_view};
use crate::color_picker;
use crate::document::UiEditorDocument;
use crate::install_dock_state;
use crate::ui as chrome;

const INSPECTOR_INPUT_PREFIX: &str = "inspector_input_";

/// Configuration for the standalone UI editor.
#[derive(Clone, Debug)]
pub struct UiEditorSettings {
    /// Project title reported to the editor shell.
    pub title: String,
    /// UI document to open. `None` starts from a built-in screen.
    pub document_path: Option<String>,
    /// File used to persist the dock layout.
    pub layout_path: Option<String>,
    /// File used to persist the active theme.
    pub theme_path: Option<String>,
    /// File used to persist the project layout.
    pub project_path: Option<String>,
    /// Built-in starter document RON, used when `document_path` is absent or
    /// cannot be read.
    pub starter: Option<String>,
    /// Logical width used to build the editor chrome root.
    pub view_width: f32,
    /// Logical height used to build the editor chrome root.
    pub view_height: f32,
}

impl Default for UiEditorSettings {
    fn default() -> Self {
        Self {
            title: "Ignit UI Editor".to_string(),
            document_path: Some("editor_document.ui.ron".to_string()),
            layout_path: Some("editor_layout.ron".to_string()),
            theme_path: Some("editor_theme.ron".to_string()),
            project_path: Some("editor_project.ron".to_string()),
            starter: None,
            view_width: 1440.0,
            view_height: 900.0,
        }
    }
}

impl UiEditorSettings {
    /// Returns default settings that open the document at `path`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui_editor::UiEditorSettings;
    ///
    /// let settings = UiEditorSettings::with_document("Assets/Scenes/screen.ui.ron");
    /// assert_eq!(
    ///     settings.document_path.as_deref(),
    ///     Some("Assets/Scenes/screen.ui.ron"),
    /// );
    /// assert_eq!(settings.title, "Ignit UI Editor");
    /// ```
    pub fn with_document(path: impl Into<String>) -> Self {
        Self {
            document_path: Some(path.into()),
            ..Default::default()
        }
    }
}

/// Per-frame editor UI state, stored as an ECS resource.
#[derive(Clone, Debug)]
pub struct EditorUiState {
    /// ID of the active document in the [`EditorShell`], if one is open.
    pub document: Option<DocumentId>,
    /// Entities spawned for the current preview document roots.
    pub preview_roots: Vec<Entity>,
    /// Document state revision last materialized as the preview.
    pub preview_revision: u64,
    /// Forces the preview to be despawned and respawned on the next frame.
    pub force_preview: bool,
    /// Last selected node ID observed by the editor.
    pub last_selection: Option<String>,
    /// Signature of the property set currently shown in the inspector, used
    /// to avoid rebuilding the panel every frame.
    pub inspector_signature: String,
    /// Property kinds keyed by property ID for parsing inspector input.
    pub inspector_kinds: HashMap<String, PropertyKind>,
    /// Floating color picker currently open from an inspector swatch.
    pub color_picker: Option<color_picker::ColorPickerState>,
    /// Document state revision last shown in the outliner.
    pub outliner_revision: u64,
    /// Selection last shown in the outliner.
    pub outliner_selection: Option<String>,
    /// Node IDs in the current outliner row order, indexed by row clicks.
    pub outliner_map: Vec<String>,
    /// Signature of the diagnostics currently displayed.
    pub diagnostics_signature: String,
    /// Signature of the theme controls currently displayed.
    pub theme_signature: String,
    /// Names of the available named themes.
    pub theme_names: Vec<String>,
    /// File path used when loading and saving the active theme.
    pub theme_path: Option<String>,
    /// File path used when loading and saving the project layout.
    pub project_path: Option<String>,
    /// Whether the open-document dialog is visible.
    pub open_dialog: bool,
    /// Current path typed into or selected in the open-document dialog.
    pub open_path: String,
    /// Candidate UI document paths shown in the open-document dialog.
    pub open_candidates: Vec<String>,
    /// Active move or resize drag on the canvas, if any.
    pub canvas_drag: Option<CanvasDrag>,
    /// Last pointer position of an active canvas pan drag, if any.
    pub pan_drag: Option<UiPoint>,
    /// Whether the preview is running in play mode with the chrome hidden.
    pub play_mode: bool,
    /// Human-readable status message shown in the toolbar.
    pub status: String,
    /// Modification time of the open document last checked for hot reload.
    pub last_modified: Option<SystemTime>,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self {
            document: None,
            preview_roots: Vec::new(),
            preview_revision: u64::MAX,
            force_preview: false,
            last_selection: None,
            inspector_signature: String::new(),
            inspector_kinds: HashMap::new(),
            color_picker: None,
            outliner_revision: u64::MAX,
            outliner_selection: None,
            outliner_map: Vec::new(),
            diagnostics_signature: String::new(),
            theme_signature: String::new(),
            theme_names: Vec::new(),
            theme_path: None,
            project_path: None,
            open_dialog: false,
            open_path: "Assets/Scenes/editor_demo.ui.ron".to_string(),
            open_candidates: Vec::new(),
            canvas_drag: None,
            pan_drag: None,
            play_mode: false,
            status: "Ready".to_string(),
            last_modified: None,
        }
    }
}

/// Module that hosts the UI document editor.
pub struct UiEditorModule {
    settings: UiEditorSettings,
}

impl UiEditorModule {
    /// Creates an editor module with the given settings.
    ///
    /// The settings are applied when [`Module::setup`] runs.
    ///
    /// # Examples
    ///
    /// ```
    /// use ignit_ui_editor::{UiEditorModule, UiEditorSettings};
    ///
    /// let module = UiEditorModule::new(UiEditorSettings::default());
    /// let _ = module;
    /// ```
    ///
    /// The following shows the intended application setup; it needs an event
    /// loop, GPU device, and filesystem access, so it is not run in doctests:
    ///
    /// ```no_run
    /// # use ignit_ui_editor::{UiEditorModule, UiEditorSettings};
    /// # fn install(app: ignit_app::App) -> ignit_app::App {
    /// app.add_module(UiEditorModule::new(
    ///     UiEditorSettings::with_document("Assets/Scenes/editor_demo.ui.ron"),
    /// ))
    /// # }
    /// ```
    pub fn new(settings: UiEditorSettings) -> Self {
        Self { settings }
    }
}

impl Module for UiEditorModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        ignit_ui::init(ecs);
        install_default_themes(ecs);

        let (mut document, mut status) = match self.settings.document_path.as_deref() {
            Some(path) if path_exists(path) => match UiEditorDocument::load(path) {
                Ok(document) => (document, format!("Opened {path}")),
                Err(error) => (
                    starter_document(self.settings.starter.as_deref()),
                    format!("Could not open {path}: {error}. Using starter screen."),
                ),
            },
            Some(path) => (
                starter_document(self.settings.starter.as_deref()),
                format!("New document at {path}"),
            ),
            None => (
                starter_document(self.settings.starter.as_deref()),
                "Starter screen".to_string(),
            ),
        };
        if self.settings.document_path.is_some() && document.path().is_none() {
            document.set_path(self.settings.document_path.clone().unwrap_or_default());
        }

        let mut shell = EditorShell::new();
        let document_id =
            shell.open_document(Box::new(document), self.settings.document_path.clone());
        shell.set_project(EditorProject::new(self.settings.title.clone(), "."));
        for panel in UiEditorPanels::descriptors() {
            shell.register_panel(panel);
        }
        shell.sync_project_documents();
        shell.push_diagnostic(Diagnostic::info(status.clone()));
        if let Some(path) = &self.settings.project_path
            && let Ok(project) = EditorProject::load(path)
        {
            shell.set_project(project);
        }
        ecs.insert_resource(shell);

        if let Some(mut dock) = ecs.get_resource_mut::<UiDockState>() {
            install_dock_state(&mut dock, self.settings.layout_path.clone());
            if let Some(path) = &self.settings.layout_path {
                dock.restore(path);
            }
        }

        if let Some(path) = &self.settings.theme_path {
            let _ = load_theme(ecs, path);
        }

        let root = chrome::build_editor_root(
            self.settings.view_width.max(1.0),
            self.settings.view_height.max(1.0),
        );
        UiBuilder::new()
            .root(root)
            .build(ecs)
            .expect("editor chrome should build");
        color_picker::ensure_wheel_texture(ecs);
        set_textbox_value(
            ecs,
            chrome::THEME_PATH_INPUT,
            self.settings
                .theme_path
                .as_deref()
                .unwrap_or("editor_theme.ron"),
        );

        let last_modified = self
            .settings
            .document_path
            .as_deref()
            .and_then(|path| fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok());

        let mut state = EditorUiState {
            document: Some(document_id),
            theme_path: self.settings.theme_path.clone(),
            project_path: self.settings.project_path.clone(),
            open_path: self
                .settings
                .document_path
                .clone()
                .unwrap_or_else(|| "Assets/Scenes/editor_demo.ui.ron".to_string()),
            last_modified,
            status: status.clone(),
            ..Default::default()
        };
        refresh_theme_names(ecs, &mut state);
        ecs.insert_resource(state);

        install_camera(ecs);

        if status.is_empty() {
            status = "Ready".to_string();
        }
        let _ = status;
        Vec::new()
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(EditorUiSystem)]
    }
}

struct EditorUiSystem;

impl UiSystem for EditorUiSystem {
    fn name(&self) -> &str {
        "ignit-ui-editor"
    }

    fn run(&mut self, world: &mut World) {
        let input = world
            .get_resource::<ignit_ui::UiFrameInput>()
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
            .get_resource::<EditorUiState>()
            .map(|state| (*state).clone())
            .unwrap_or_default();

        handle_shortcuts(world, &mut state, &input);
        handle_events(world, &mut state, &events);
        color_picker::update_pointer(
            world,
            &mut state.color_picker,
            chrome::COLOR_PICKER_PREFIX,
            INSPECTOR_INPUT_PREFIX,
            &input,
        );
        check_hot_reload(world, &mut state);
        handle_canvas(world, &mut state, &input);

        hide_floating_scene_body(world);
        update_preview_view(world, &state);
        refresh_preview(world, &mut state);
        rebuild_outliner(world, &mut state);
        rebuild_inspector(world, &mut state);
        rebuild_themes(world, &mut state);
        rebuild_diagnostics(world, &mut state);
        update_outline(world, &state);
        update_toolbar_labels(world, &state);
        if input.primary_released {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.commit_pending("Edit");
            }
            if state.canvas_drag.take().is_some() || state.pan_drag.take().is_some() {
                state.inspector_signature.clear();
            }
            rebuild_inspector(world, &mut state);
        }
        world.insert_resource(state);
    }
}

fn install_default_themes(ecs: &mut World) {
    if let Some(mut themes) = ecs.get_resource_mut::<UiThemes>() {
        themes
            .named
            .entry("dark".to_string())
            .or_insert_with(ignit_ui::UiTheme::dark);
        themes
            .named
            .entry("light".to_string())
            .or_insert_with(ignit_ui::UiTheme::light);
    }
}

fn install_camera(ecs: &mut World) {
    if ecs.get_resource::<ActiveCamera>().is_some() {
        return;
    }
    let camera = ecs.spawn_entity();
    let _ = ecs.attach_component(
        &camera,
        CameraDescriptor {
            label: "UI editor camera".into(),
            aspect: 16.0 / 9.0,
            fovy: Rad(std::f32::consts::FRAC_PI_4),
            projection_mode: Default::default(),
            ortho_height: 10.0,
            near: 0.1,
            far: 100.0,
            global_gamma: 2.2,
        },
    );
    let _ = ecs.attach_component(&camera, Position(Point3::new(0.0, 1.0, 5.0)));
    let _ = ecs.attach_component(&camera, Rotation::identity());
    ecs.insert_resource(ActiveCamera(camera));
    if ecs
        .get_resource::<EnvironmentDescriptorResource>()
        .is_none()
    {
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::None,
        )));
    }
}

fn starter_document(source: Option<&str>) -> UiEditorDocument {
    if let Some(source) = source
        && let Ok(document) = UiEditorDocument::from_ron(source)
    {
        return document;
    }
    let mut root = UiDocumentNode::new("screen")
        .layout(
            UiLayout::column()
                .width_full()
                .height_full()
                .padding(32.0)
                .gap(14.0),
        )
        .style(
            UiStyle::default()
                .background(UiColor::token("bg"))
                .class("panel"),
        )
        .child(
            UiDocumentNode::new("headline")
                .text("Ignit UI Editor")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 30.0,
                    weight: 700,
                    color: UiColor::token("text"),
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new("subtitle")
                .text("Edit this screen in the outliner, inspector, and canvas.")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 15.0,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new("actions")
                .layout(UiLayout::row().height(44.0).gap(10.0))
                .child(
                    UiDocumentNode::new("primary_button")
                        .layout(
                            UiLayout::row()
                                .size(160.0, 40.0)
                                .justify(ignit_ui::UiJustify::Center)
                                .align_items(ignit_ui::UiAlign::Center),
                        )
                        .widget(UiWidgetSpec::Button {
                            label: "Primary action".into(),
                        })
                        .focusable()
                        .style(UiStyle::default().class("panel"))
                        .child(
                            UiDocumentNode::new("primary_label")
                                .text("Primary action")
                                .style(UiStyle::default().padding_text(UiTextStyle {
                                    size: 14.0,
                                    ..Default::default()
                                })),
                        ),
                )
                .child(
                    UiDocumentNode::new("basic_toggle")
                        .layout(UiLayout::default().size(48.0, 28.0))
                        .widget(UiWidgetSpec::Toggle { on: true })
                        .focusable()
                        .style(UiStyle::default().class("panel")),
                ),
        )
        .child(
            UiDocumentNode::new("card")
                .layout(
                    UiLayout::column()
                        .width(420.0)
                        .height(180.0)
                        .padding(18.0)
                        .gap(8.0),
                )
                .style(UiStyle::default().class("panel"))
                .child(UiDocumentNode::new("card_title").text("Card").style(
                    UiStyle::default().padding_text(UiTextStyle {
                        size: 20.0,
                        weight: 600,
                        ..Default::default()
                    }),
                ))
                .child(
                    UiDocumentNode::new("card_body")
                        .text(
                            "Select any node to edit its layout, style, text, action, and widget.",
                        )
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 14.0,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        })),
                ),
        );
    root.view = Some(UiView::new(1440.0, 900.0));
    UiEditorDocument::new(UiDocument {
        version: ignit_ui::UI_DOCUMENT_VERSION,
        roots: vec![root],
    })
}

// ---------------------------------------------------------------------------
// Event handling
// ---------------------------------------------------------------------------

fn handle_shortcuts(world: &mut World, state: &mut EditorUiState, input: &UiInputState) {
    let ctrl = input.modifiers.ctrl;
    if ctrl
        && (input.key_pressed(UiKey::Character('s')) || input.key_pressed(UiKey::Character('S')))
    {
        save_document(world, state);
    }
    if ctrl
        && (input.key_pressed(UiKey::Character('o')) || input.key_pressed(UiKey::Character('O')))
    {
        set_open_dialog(world, state, true);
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
    if input.key_pressed(UiKey::Escape) && state.play_mode {
        set_play_mode(world, state, false);
    }
    if (input.key_pressed(UiKey::Delete) || input.key_pressed(UiKey::Backspace))
        && !world
            .get_resource::<UiInputCapture>()
            .is_some_and(|capture| capture.text)
        && !state.play_mode
    {
        run_command(world, state, EditorCommand::RemoveSelection);
    }
}

fn handle_events(world: &mut World, state: &mut EditorUiState, events: &[UiEvent]) {
    let mut selection: Option<String> = None;
    let mut toolbar: Vec<String> = Vec::new();
    let mut properties: Vec<(String, String)> = Vec::new();
    let mut theme_events: Vec<(String, String)> = Vec::new();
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
                } else if color_picker::is_close(chrome::COLOR_PICKER_PREFIX, id) {
                    picker_close = true;
                } else if id.starts_with(&format!("{}_", chrome::COLOR_PICKER_PREFIX)) {
                    picker_clicks.push(id.to_string());
                } else if let Some(index) = id.strip_prefix("outliner_row_") {
                    if let Ok(index) = index.parse::<usize>()
                        && let Some(node) = state.outliner_map.get(index)
                    {
                        selection = Some(node.clone());
                    }
                } else if let Some(index) = id.strip_prefix("open_candidate_") {
                    if let Ok(index) = index.parse::<usize>()
                        && let Some(candidate) = state.open_candidates.get(index).cloned()
                    {
                        state.open_path = candidate.clone();
                        set_textbox_value(world, chrome::OPEN_PATH_INPUT, &candidate);
                        rebuild_open_list(world, state);
                    }
                } else if id == "open_confirm" {
                    let path = state.open_path.clone();
                    open_from_path(world, state, &path);
                } else if id == "open_cancel" {
                    set_open_dialog(world, state, false);
                } else if id.starts_with("toolbar_") {
                    toolbar.push(id.to_string());
                }
            }
            UiEvent::ValueChanged { id, value, .. } if id.as_str() == chrome::OPEN_PATH_INPUT => {
                state.open_path = value.clone();
            }
            UiEvent::Submit { id, value, .. } if id.as_str() == chrome::OPEN_PATH_INPUT => {
                state.open_path = value.clone();
                open_from_path(world, state, &value.clone());
            }
            UiEvent::ValueChanged { id, value, .. } | UiEvent::Submit { id, value, .. } => {
                let id = id.as_str();
                if id.starts_with(&format!("{}_", chrome::COLOR_PICKER_PREFIX)) {
                    picker_events.push((id.to_string(), value.clone()));
                } else if let Some(property) = id.strip_prefix(INSPECTOR_INPUT_PREFIX) {
                    properties.push((property.to_string(), value.clone()));
                } else if id == chrome::THEME_PATH_INPUT {
                    state.theme_path = Some(value.clone());
                } else if id == "theme_active" {
                    theme_events.push(("theme_active".to_string(), value.clone()));
                } else if id.starts_with("theme_color_")
                    || id.starts_with("theme_spacing_")
                    || id.starts_with("theme_radius_")
                {
                    theme_events.push((id.to_string(), value.clone()));
                }
            }
            UiEvent::Action { id, .. } if id.as_str().starts_with("toolbar_") => {
                toolbar.push(id.to_string());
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
        state.force_preview = false;
    }
    if picker_close {
        color_picker::close(world, &mut state.color_picker, chrome::COLOR_PICKER_PREFIX);
    }
    if let Some(swatch) = picker_clicked {
        color_picker::open_from_swatch(
            world,
            &mut state.color_picker,
            chrome::COLOR_PICKER_PREFIX,
            chrome::ROOT,
            INSPECTOR_INPUT_PREFIX,
            &swatch,
        );
    }
    for click in picker_clicks {
        color_picker::handle_click(
            world,
            &mut state.color_picker,
            chrome::COLOR_PICKER_PREFIX,
            &click,
        );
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
                        chrome::COLOR_PICKER_PREFIX,
                        INSPECTOR_INPUT_PREFIX,
                        &property,
                        color,
                    );
                }
            }
            Err(error) => state.status = format!("{property}: {error}"),
        }
    }
    for (id, raw) in picker_events {
        color_picker::handle_event(
            world,
            &mut state.color_picker,
            chrome::COLOR_PICKER_PREFIX,
            INSPECTOR_INPUT_PREFIX,
            &id,
            &raw,
        );
    }

    for (id, raw) in theme_events {
        apply_theme_event(world, state, &id, &raw);
    }

    for id in toolbar {
        handle_toolbar(world, state, &id);
    }
}

fn toggle_viewport(world: &mut World, state: &mut EditorUiState) {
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

fn handle_toolbar(world: &mut World, state: &mut EditorUiState, id: &str) {
    match id {
        "toolbar_save" => save_document(world, state),
        "toolbar_open" => set_open_dialog(world, state, true),
        "toolbar_close" => close_document(world, state),
        "toolbar_viewport" => toggle_viewport(world, state),
        "toolbar_undo" => undo(world, state),
        "toolbar_redo" => redo(world, state),
        "toolbar_add" => run_command(world, state, EditorCommand::AddItem),
        "toolbar_add_sibling" => run_command(world, state, EditorCommand::AddSibling),
        "toolbar_delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "toolbar_up" => run_command(world, state, EditorCommand::MoveUp),
        "toolbar_down" => run_command(world, state, EditorCommand::MoveDown),
        "toolbar_reparent" => run_command(world, state, EditorCommand::ReparentOut),
        "toolbar_duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "toolbar_play" => {
            set_play_mode(world, state, !state.play_mode);
        }
        "toolbar_device" => {
            let next = world
                .get_resource::<EditorShell>()
                .map(|shell| shell.preview().device.next())
                .unwrap_or(DevicePreset::Desktop);
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.preview_mut().set_device(next);
            }
            state.status = format!("Preview: {}", next.label());
        }
        "toolbar_zoom_in" => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.preview_mut().zoom_in();
            }
        }
        "toolbar_zoom_out" => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.preview_mut().zoom_out();
            }
        }
        "toolbar_reset_view" => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.preview_mut().reset_view();
            }
        }
        "toolbar_save_theme" => save_theme(world, state),
        "toolbar_load_theme" => reload_theme(world, state),
        _ => {}
    }
}

fn run_command(world: &mut World, state: &mut EditorUiState, command: EditorCommand) {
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

fn save_document(world: &mut World, state: &mut EditorUiState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            let saved = shell.save_active();
            if saved.is_ok() {
                shell.sync_project_documents();
                let project = shell.project().clone();
                let path = state.project_path.clone();
                if let Some(path) = path {
                    let _ = project.save(&path);
                }
            }
            saved
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    let ok = result.is_ok();
    state.status = match result {
        Ok(_) => "Saved".to_string(),
        Err(error) => error,
    };
    if ok {
        state.last_modified = world
            .get_resource::<EditorShell>()
            .and_then(|shell| {
                shell
                    .active_id()
                    .and_then(|id| shell.document_path(id).map(str::to_string))
            })
            .and_then(|path| fs::metadata(path).ok())
            .and_then(|metadata| metadata.modified().ok());
    }
    rebuild_diagnostics(world, state);
}

fn set_open_dialog(world: &mut World, state: &mut EditorUiState, open: bool) {
    state.open_dialog = open;
    if let Some(entity) = ui_entity(world, chrome::OPEN_DIALOG) {
        if let Some(store) = world.get_component_store_mut::<UiWidget>()
            && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
            && let UiWidgetSpec::Modal { open: current } = &mut widget.spec
        {
            *current = open;
        }
        if let Some(store) = world.get_component_store_mut::<UiStyle>()
            && let Some(style) = store.get_mut_store().get_component_mut(entity.index)
        {
            style.visible = Some(open);
        }
        mark_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
    }
    if open {
        refresh_open_candidates(state);
        rebuild_open_list(world, state);
        set_textbox_value(world, chrome::OPEN_PATH_INPUT, &state.open_path);
        if let Some(handle) = UiHandle::find(world, &ignit_ui::UiId::from(chrome::OPEN_PATH_INPUT))
        {
            handle.focus(world);
        }
    }
}

fn refresh_open_candidates(state: &mut EditorUiState) {
    let mut candidates = Vec::new();
    for directory in ["Assets/Scenes", "Assets", "Examples/editor/Assets/Scenes"] {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.to_string_lossy();
            if path.is_file() && is_ui_document_path(&path) {
                candidates.push(name.into_owned());
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates.truncate(64);
    state.open_candidates = candidates;
}

fn is_ui_document_path(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return false;
    };
    DocumentFormat::from_extension(extension).is_some()
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.to_ascii_lowercase().ends_with(".ui"))
}

fn rebuild_open_list(world: &mut World, state: &EditorUiState) {
    let Some(list) = ui_entity(world, chrome::OPEN_LIST) else {
        return;
    };
    clear_children(world, list);
    if state.open_candidates.is_empty() {
        let row = chrome::list_row("open_empty", "No .ui documents found", false);
        ignit_ui::spawn_subtree(world, &row, list);
        return;
    }
    for (index, candidate) in state.open_candidates.iter().enumerate() {
        let row = chrome::list_row(
            format!("open_candidate_{index}"),
            candidate,
            candidate == &state.open_path,
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
}

fn set_textbox_value(world: &mut World, id: &str, value: &str) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let _ = world.attach_component(&entity, UiText::new(value));
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let UiWidgetSpec::TextBox { value: current, .. } = &mut widget.spec
    {
        *current = value.to_string();
    }
    mark_dirty(world, entity, UiDirty::TEXT | UiDirty::LAYOUT);
}

fn open_from_path(world: &mut World, state: &mut EditorUiState, path: &str) {
    let path = path.trim();
    if path.is_empty() {
        state.status = "Open path is empty".to_string();
        return;
    }
    let dirty = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_document().map(|document| document.is_dirty()))
        .unwrap_or(false);
    if dirty {
        state.status = "Save or close the current document before opening another".to_string();
        return;
    }
    match UiEditorDocument::load(path) {
        Ok(document) => {
            let mut new_id = None;
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                if let Some(old) = shell.active_id() {
                    shell.close_document(old);
                }
                new_id = Some(shell.open_document(Box::new(document), Some(path.to_string())));
                shell.sync_project_documents();
            }
            state.document = new_id;
            state.open_path = path.to_string();
            state.force_preview = true;
            state.preview_revision = u64::MAX;
            state.outliner_revision = u64::MAX;
            state.outliner_selection = None;
            state.outliner_map.clear();
            state.inspector_signature.clear();
            state.diagnostics_signature.clear();
            state.last_modified = fs::metadata(path)
                .ok()
                .and_then(|metadata| metadata.modified().ok());
            state.status = format!("Opened {path}");
            set_open_dialog(world, state, false);
        }
        Err(error) => {
            state.status = format!("Open failed: {error}");
        }
    }
}

fn close_document(world: &mut World, state: &mut EditorUiState) {
    let (id, dirty) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        let id = shell.active_id();
        let dirty = shell
            .active_document()
            .is_some_and(|document| document.is_dirty());
        (id, dirty)
    };
    let Some(id) = id else {
        state.status = "No document to close".to_string();
        return;
    };
    if dirty {
        state.status = "Save or discard local changes before closing".to_string();
        return;
    }
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.close_document(id);
    }
    state.document = None;
    state.preview_roots.clear();
    state.preview_revision = u64::MAX;
    state.force_preview = true;
    state.outliner_map.clear();
    state.outliner_revision = u64::MAX;
    state.outliner_selection = None;
    state.inspector_signature.clear();
    state.diagnostics_signature.clear();
    state.status = "Closed document".to_string();
}

fn undo(world: &mut World, state: &mut EditorUiState) {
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

fn redo(world: &mut World, state: &mut EditorUiState) {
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

fn set_play_mode(world: &mut World, state: &mut EditorUiState, play: bool) {
    state.play_mode = play;
    if let Some(handle) = UiHandle::find(world, &ignit_ui::UiId::from(chrome::ROOT)) {
        handle.set_visible(world, !play);
    }
    state.status = if play {
        "Play mode: press Escape to return".to_string()
    } else {
        "Edit mode".to_string()
    };
}

// ---------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------

fn handle_canvas(world: &mut World, state: &mut EditorUiState, input: &UiInputState) {
    if state.play_mode {
        return;
    }
    let preview = world
        .get_resource::<EditorShell>()
        .map(|shell| *shell.preview())
        .unwrap_or_default();
    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap_or_default();
    let Some(viewport) = viewport.rect() else {
        state.pan_drag = None;
        state.canvas_drag = None;
        return;
    };
    let canvas = canvas_rect(viewport);

    // Cursor feedback for the canvas resize grip. An active resize keeps the
    // cursor even when the pointer leaves the grip or the canvas. This runs
    // after `ignit_ui_render`'s update system, so the write is not overwritten
    // by the UI phase's published cursor.
    let resizing =
        matches!(state.canvas_drag.as_ref(), Some(CanvasDrag::Resize { .. })) && input.primary_down;
    let over_grip = canvas.contains(input.pointer)
        && ignit_ui::window_at(world, input.pointer).is_none()
        && hit_test_preview(world, state, input.pointer, preview.zoom).is_some_and(|id| {
            preview_rect(world, &id).is_some_and(|rect| {
                near_resize_grip(rect, logical_point(input.pointer, preview.zoom))
            })
        });
    if resizing || over_grip {
        set_canvas_resize_cursor(world);
    }

    if ignit_ui::window_at(world, input.pointer).is_some()
        || color_picker::contains_pointer(world, chrome::COLOR_PICKER_PREFIX, input.pointer)
    {
        if input.primary_released {
            state.pan_drag = None;
            state.canvas_drag = None;
        }
        return;
    }

    if input.wheel.y.abs() > 0.01 && canvas.contains(input.pointer) {
        // Positive wheel is scroll-down; scrolling down zooms out.
        let factor = if input.wheel.y > 0.0 { 1.0 / 1.1 } else { 1.1 };
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.preview_mut().set_zoom(preview.zoom * factor);
        }
        return;
    }

    if input.primary_pressed && canvas.contains(input.pointer) {
        if input.modifiers.alt {
            state.pan_drag = Some(input.pointer);
            return;
        }
        let hit = hit_test_preview(world, state, input.pointer, preview.zoom);
        if let Some(id) = hit {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.select_one(id.clone());
            }
            state.canvas_drag = start_drag(world, &id, input.pointer, preview.zoom);
            state.status = format!("Selected {id}");
        } else if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.select(Selection::none());
        }
    }

    if let Some(origin) = state.pan_drag
        && input.primary_down
    {
        let delta = UiPoint::new(input.pointer.x - origin.x, input.pointer.y - origin.y);
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            let preview = shell.preview_mut();
            preview.pan_by(delta.x, delta.y);
        }
        state.pan_drag = Some(input.pointer);
    }

    if let Some(drag) = state.canvas_drag.clone()
        && input.primary_down
    {
        let (id, updates) = match &drag {
            CanvasDrag::Move { id, .. } | CanvasDrag::Resize { id, .. } => {
                (id.clone(), drag.updates(input.pointer, preview.zoom))
            }
        };
        for (property, value) in updates {
            crate::canvas::apply_preview_layout_property(world, &id, property, &value);
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                let _ = shell.set_property_live(property, value);
            }
        }
    }
}

/// Screen point to preview-local logical coordinates.
fn logical_point(point: UiPoint, zoom: f32) -> UiPoint {
    UiPoint::new(point.x / zoom.max(0.01), point.y / zoom.max(0.01))
}

/// Sets the diagonal resize cursor used by the canvas grip.
fn set_canvas_resize_cursor(world: &mut World) {
    if let Some(mut capture) = world.get_resource_mut::<InputCapture>() {
        capture.cursor = Some(CursorIcon::ResizeNwSe);
    }
}

fn start_drag(world: &World, id: &str, point: UiPoint, zoom: f32) -> Option<CanvasDrag> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<UiEditorDocument>()?;
    crate::canvas::start_drag(world, document, id, point, zoom)
}

fn hit_test_preview(
    world: &World,
    _state: &EditorUiState,
    point: UiPoint,
    zoom: f32,
) -> Option<String> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<UiEditorDocument>()?;
    let logical = UiPoint::new(point.x / zoom.max(0.01), point.y / zoom.max(0.01));
    crate::canvas::hit_test_document(world, document.document(), logical)
}

// ---------------------------------------------------------------------------
// Preview materialization
// ---------------------------------------------------------------------------

fn refresh_preview(world: &mut World, state: &mut EditorUiState) {
    let preview = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        shell
            .active_document()
            .and_then(|document| document.as_any().downcast_ref::<UiEditorDocument>())
            .map(|document| (document.document().clone(), document.state_revision()))
    };
    let Some((document, revision)) = preview else {
        if !state.preview_roots.is_empty() || state.force_preview {
            ignit_ui::despawn_document(world, "editor_preview");
            state.preview_roots.clear();
            state.preview_revision = u64::MAX;
            state.force_preview = false;
        }
        return;
    };
    if revision == state.preview_revision && !state.force_preview {
        return;
    }
    // The active drag updates the spawned node's layout directly. Respawning
    // here would destroy the node under the pointer on every drag frame.
    if state.canvas_drag.is_some() && !state.force_preview {
        return;
    }
    ignit_ui::despawn_document(world, "editor_preview");
    match ignit_ui::spawn_document(world, &document, Some("editor_preview")) {
        Ok(roots) => {
            state.preview_roots = roots;
            state.preview_revision = revision;
            state.force_preview = false;
            update_preview_view(world, state);
            for root in &state.preview_roots {
                if let Some(store) = world.get_component_store_mut::<UiView>()
                    && let Some(view) = store.get_mut_store().get_component_mut(root.index)
                {
                    view.order = 0;
                }
            }
            if let Err(error) = document.validate() {
                state.status = error;
            }
        }
        Err(error) => {
            state.status = format!("Preview failed: {error}");
            state.preview_roots.clear();
        }
    }
}

/// The UI editor never renders a 3D scene, so the floating viewport window's
/// scene image stays hidden while the preview root paints over its body.
fn hide_floating_scene_body(world: &mut World) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(FLOATING_VIEWPORT_BODY)) {
        let current = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(handle.entity.index)
                .and_then(|style| style.visible)
        });
        if current != Some(false) {
            handle.set_visible(world, false);
        }
    }
}

fn update_preview_view(world: &mut World, state: &EditorUiState) {
    let window_scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.01);
    if state.play_mode {
        let (width, height) = window_logical_size(world);
        for root in &state.preview_roots {
            if let Some(store) = world.get_component_store_mut::<UiView>()
                && let Some(view) = store.get_mut_store().get_component_mut(root.index)
            {
                *view = UiView {
                    size: UiSize::new(width, height),
                    offset: UiPoint::ZERO,
                    scale: window_scale,
                    order: 20,
                    visible: true,
                    modal: false,
                };
            }
        }
        return;
    }
    let preview = world
        .get_resource::<EditorShell>()
        .map(|shell| *shell.preview())
        .unwrap_or_default();
    let viewport = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .unwrap_or_default();
    let Some(viewport) = viewport.rect() else {
        for root in &state.preview_roots {
            if let Some(store) = world.get_component_store_mut::<UiView>()
                && let Some(view) = store.get_mut_store().get_component_mut(root.index)
            {
                view.visible = false;
            }
        }
        return;
    };
    let canvas = canvas_rect(viewport);
    let next = preview_view(canvas, &preview, window_scale);
    for root in &state.preview_roots {
        if let Some(store) = world.get_component_store_mut::<UiView>()
            && let Some(view) = store.get_mut_store().get_component_mut(root.index)
        {
            *view = next;
        }
    }
}

fn path_exists(path: &str) -> bool {
    Path::new(path).exists()
        || ignit_file_manager::FileManager::global().is_ok_and(|manager| manager.asset_exists(path))
}

fn window_logical_size(world: &World) -> (f32, f32) {
    let scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.01);
    world
        .get_resource::<WindowSize>()
        .map(|size| (size.0.x as f32 / scale, size.0.y as f32 / scale))
        .filter(|(width, height)| *width > 0.0 && *height > 0.0)
        .unwrap_or((1440.0, 900.0))
}

fn canvas_rect(viewport: UiRect) -> UiRect {
    viewport
}

fn update_outline(world: &mut World, state: &EditorUiState) {
    let Some(handle) = UiHandle::find(world, &ignit_ui::UiId::from(chrome::SELECTION_OUTLINE))
    else {
        return;
    };
    let hide = state.play_mode
        || world
            .get_resource::<EditorShell>()
            .and_then(|shell| shell.selection().primary().map(str::to_string))
            .is_none();
    if hide {
        set_outline_visible(world, &handle, false);
        return;
    }
    let selection = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.selection().primary().map(str::to_string))
        .unwrap_or_default();
    let Some(rect) = preview_rect(world, &selection) else {
        set_outline_visible(world, &handle, false);
        return;
    };
    let zoom = world
        .get_resource::<EditorShell>()
        .map(|shell| shell.preview().zoom)
        .unwrap_or(1.0);
    let rect = UiRect::new(
        rect.x * zoom,
        rect.y * zoom,
        rect.width * zoom,
        rect.height * zoom,
    );
    let target = UiLayout::default()
        .absolute()
        .inset(ignit_ui::UiEdges {
            left: UiDimension::Length(rect.x),
            right: UiDimension::Auto,
            top: UiDimension::Length(rect.y),
            bottom: UiDimension::Auto,
        })
        .size(rect.width.max(1.0), rect.height.max(1.0));
    let changed = world
        .get_component_store::<UiLayout>()
        .and_then(|store| {
            store.get_component(handle.entity.index).map(|layout| {
                layout.inset.left != target.inset.left
                    || layout.inset.top != target.inset.top
                    || layout.width != target.width
                    || layout.height != target.height
            })
        })
        .unwrap_or(true);
    if changed {
        handle.set_layout(world, target);
    }
    set_outline_visible(world, &handle, true);
}

fn set_outline_visible(world: &mut World, handle: &UiHandle, visible: bool) {
    let current = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(handle.entity.index)
            .and_then(|style| style.visible)
    });
    if current != Some(visible) {
        handle.set_visible(world, visible);
    }
}

fn update_toolbar_labels(world: &mut World, state: &EditorUiState) {
    let (title, device, dirty, undo, redo) = world
        .get_resource::<EditorShell>()
        .map(|shell| {
            let dirty = shell
                .active_document()
                .is_some_and(|document| document.is_dirty());
            (
                shell
                    .active_document()
                    .map(|document| document.title())
                    .unwrap_or_else(|| "No document".to_string()),
                shell.preview().device.label(),
                dirty,
                shell.undo_label().unwrap_or("nothing").to_string(),
                shell.redo_label().unwrap_or("nothing").to_string(),
            )
        })
        .unwrap_or_else(|| {
            (
                "No document".into(),
                "Desktop".into(),
                false,
                "nothing".into(),
                "nothing".into(),
            )
        });
    let status = format!(
        "{} {} · {} · undo: {} · redo: {} · {}",
        title,
        if dirty { "●" } else { "" },
        device,
        undo,
        redo,
        state.status
    );
    set_label(world, chrome::STATUS, &status);
    set_label(
        world,
        "toolbar_device_label",
        device.split('·').next().unwrap_or("Device").trim(),
    );
    set_label(
        world,
        "toolbar_play_label",
        if state.play_mode { "Edit" } else { "Play" },
    );
}

fn mark_dirty(world: &mut World, entity: Entity, dirty: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(current) = store.get_mut_store().get_component_mut(entity.index)
    {
        *current |= dirty;
    }
}

fn set_label(world: &mut World, id: &str, value: &str) {
    let Some(entity) = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(&id.into()))
    else {
        return;
    };
    let current = world
        .get_component_store::<UiText>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|text| text.value.clone())
        })
        .unwrap_or_default();
    if current == value {
        return;
    }
    let _ = world.attach_component(&entity, UiText::new(value));
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(current) = store.get_mut_store().get_component_mut(entity.index)
    {
        *current = *current | UiDirty::TEXT | UiDirty::LAYOUT;
    }
}

// ---------------------------------------------------------------------------
// Dynamic panels
// ---------------------------------------------------------------------------

fn rebuild_outliner(world: &mut World, state: &mut EditorUiState) {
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
    let Some(list) = ui_entity(world, chrome::OUTLINER_LIST) else {
        return;
    };
    clear_children(world, list);
    for (index, row) in rows.iter().enumerate() {
        let selected = selection.as_deref() == Some(row.id.as_str());
        let node = chrome::outliner_row(
            format!("outliner_row_{index}"),
            &row.label,
            row.depth,
            &row.ancestors_last,
            row.is_last,
            row.has_children,
            selected,
        );
        ignit_ui::spawn_subtree(world, &node, list);
    }
}

fn rebuild_inspector(world: &mut World, state: &mut EditorUiState) {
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
        color_picker::close(world, &mut state.color_picker, chrome::COLOR_PICKER_PREFIX);
    }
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
    let Some(list) = ui_entity(world, chrome::INSPECTOR_LIST) else {
        return;
    };
    clear_children(world, list);
    let mut group = String::new();
    for property in properties {
        if property.group != group {
            group = property.group.clone();
            let header = chrome::section(
                group.clone(),
                format!("inspector_group_{}", chrome::widget_safe(&group)),
            );
            ignit_ui::spawn_subtree(world, &header, list);
        }
        state
            .inspector_kinds
            .insert(property.id.clone(), property.kind.clone());
        let input = inspector_input(&property);
        let row = chrome::property_row(
            format!("inspector_row_{}", chrome::widget_safe(&property.id)),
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
        PropertyKind::Number { .. } => chrome::text_field(
            id,
            format_number(property.value.number().unwrap_or(0.0)),
            true,
            190.0,
        ),
        PropertyKind::Integer { .. } => chrome::text_field(
            id,
            property.value.integer().unwrap_or(0).to_string(),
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

fn rebuild_themes(world: &mut World, state: &mut EditorUiState) {
    refresh_theme_names(world, state);
    let (name, colors, spacing, radii) = {
        let Some(themes) = world.get_resource::<UiThemes>() else {
            return;
        };
        let mut colors: Vec<(String, [f32; 4])> = themes
            .active
            .colors
            .iter()
            .map(|(name, color)| (name.clone(), *color))
            .collect();
        colors.sort_by(|a, b| a.0.cmp(&b.0));
        let mut spacing: Vec<(String, f32)> = themes
            .active
            .spacing
            .iter()
            .map(|(name, value)| (name.clone(), *value))
            .collect();
        spacing.sort_by(|a, b| a.0.cmp(&b.0));
        let mut radii: Vec<(String, f32)> = themes
            .active
            .radii
            .iter()
            .map(|(name, value)| (name.clone(), *value))
            .collect();
        radii.sort_by(|a, b| a.0.cmp(&b.0));
        (themes.active.name.clone(), colors, spacing, radii)
    };
    let signature = format!(
        "{name}|{}|{}|{}",
        colors
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(","),
        spacing
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(","),
        radii
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(","),
    );
    if signature == state.theme_signature {
        return;
    }
    state.theme_signature = signature;
    let Some(list) = ui_entity(world, chrome::THEMES_LIST) else {
        return;
    };
    clear_children(world, list);
    for (name, color) in colors {
        let row = chrome::property_row(
            format!("theme_color_row_{}", chrome::widget_safe(&name)),
            name.clone(),
            chrome::text_field(
                format!("theme_color_{name}"),
                format_hex(color),
                false,
                115.0,
            ),
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
    let spacing_header = chrome::section("Spacing", "themes_spacing_header");
    ignit_ui::spawn_subtree(world, &spacing_header, list);
    for (name, value) in spacing {
        let row = chrome::property_row(
            format!("theme_spacing_row_{}", chrome::widget_safe(&name)),
            name.clone(),
            chrome::text_field(
                format!("theme_spacing_{name}"),
                format_number(value as f64),
                true,
                115.0,
            ),
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
    let radii_header = chrome::section("Radii", "themes_radii_header");
    ignit_ui::spawn_subtree(world, &radii_header, list);
    for (name, value) in radii {
        let row = chrome::property_row(
            format!("theme_radius_row_{}", chrome::widget_safe(&name)),
            name.clone(),
            chrome::text_field(
                format!("theme_radius_{name}"),
                format_number(value as f64),
                true,
                115.0,
            ),
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
    update_theme_dropdown(world, state);
}

fn refresh_theme_names(world: &World, state: &mut EditorUiState) {
    let mut names: Vec<String> = world
        .get_resource::<UiThemes>()
        .map(|themes| themes.named.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    if names.is_empty() {
        names = vec!["dark".into(), "light".into()];
    }
    state.theme_names = names;
}

fn update_theme_dropdown(world: &mut World, state: &EditorUiState) {
    let Some(entity) = ui_entity(world, "theme_active") else {
        return;
    };
    let active = world
        .get_resource::<UiThemes>()
        .map(|themes| themes.active.name.clone())
        .unwrap_or_else(|| "dark".to_string());
    let selected = state
        .theme_names
        .iter()
        .position(|name| name == &active)
        .unwrap_or(0);
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
    {
        widget.spec = UiWidgetSpec::Dropdown {
            options: state.theme_names.clone(),
            selected,
            open: false,
        };
    }
}

fn apply_theme_event(world: &mut World, state: &mut EditorUiState, id: &str, raw: &str) {
    if id == "theme_active" {
        let Some(index) = raw.parse::<usize>().ok() else {
            return;
        };
        let Some(name) = state.theme_names.get(index).cloned() else {
            return;
        };
        if let Some(mut themes) = world.get_resource_mut::<UiThemes>()
            && let Some(theme) = themes.named.get(&name).cloned()
        {
            themes.active = theme;
            state.theme_signature.clear();
            state.status = format!("Theme: {name}");
        }
        return;
    }
    if let Some(name) = id.strip_prefix("theme_color_") {
        let Some(color) = parse_hex(raw) else {
            state.status = format!("Invalid colour '{raw}'");
            return;
        };
        if let Some(mut themes) = world.get_resource_mut::<UiThemes>() {
            themes.active.set_color(name, color);
            let active_name = themes.active.name.clone();
            if let Some(named) = themes.named.get_mut(&active_name) {
                named.set_color(name, color);
            }
        }
        return;
    }
    if let Some(name) = id.strip_prefix("theme_spacing_") {
        if let Ok(value) = raw.parse::<f32>()
            && let Some(mut themes) = world.get_resource_mut::<UiThemes>()
        {
            themes.active.set_spacing(name, value.max(0.0));
            let active_name = themes.active.name.clone();
            if let Some(named) = themes.named.get_mut(&active_name) {
                named.set_spacing(name, value.max(0.0));
            }
        }
        return;
    }
    if let Some(name) = id.strip_prefix("theme_radius_")
        && let Ok(value) = raw.parse::<f32>()
        && let Some(mut themes) = world.get_resource_mut::<UiThemes>()
    {
        themes.active.set_radius(name, value.max(0.0));
        let active_name = themes.active.name.clone();
        if let Some(named) = themes.named.get_mut(&active_name) {
            named.set_radius(name, value.max(0.0));
        }
    }
}

fn rebuild_diagnostics(world: &mut World, state: &mut EditorUiState) {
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
    let Some(list) = ui_entity(world, chrome::DIAGNOSTICS_LIST) else {
        return;
    };
    clear_children(world, list);
    if diagnostics.is_empty() {
        let row = chrome::list_row("diagnostics_ok", "No diagnostics", false);
        ignit_ui::spawn_subtree(world, &row, list);
        return;
    }
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        let color = match diagnostic.severity {
            DiagnosticSeverity::Error => "danger",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "text_muted",
        };
        let node = UiDocumentNode::new(format!("diagnostics_line_{index}"))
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
        .get_component_store::<UiNode>()
        .and_then(|store| {
            store
                .get_component(parent.index)
                .map(|node| node.children.clone())
        })
        .unwrap_or_default();
    if let Some(store) = world.get_component_store_mut::<UiNode>()
        && let Some(node) = store.get_mut_store().get_component_mut(parent.index)
    {
        node.children.clear();
    }
    for child in children {
        ignit_ui::despawn_subtree(world, child);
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
        3 => (
            u8::from_str_radix(&raw[0..1], 16).ok()? * 17,
            u8::from_str_radix(&raw[1..2], 16).ok()? * 17,
            u8::from_str_radix(&raw[2..3], 16).ok()? * 17,
            255,
        ),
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

fn check_hot_reload(world: &mut World, state: &mut EditorUiState) {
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
    match UiEditorDocument::load(&path) {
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

fn save_theme(world: &mut World, state: &mut EditorUiState) {
    let Some(path) = state.theme_path.clone() else {
        state.status = "No theme path configured".to_string();
        return;
    };
    let source = world
        .get_resource::<UiThemes>()
        .map(|themes| themes.active.clone())
        .and_then(|theme| theme.to_source(DocumentFormat::from_path(&path)).ok());
    let Some(source) = source else {
        state.status = "Could not serialize theme".to_string();
        return;
    };
    state.status = match ignit_editor::atomic_write(Path::new(&path), &source) {
        Ok(()) => format!("Theme saved to {path}"),
        Err(error) => format!("Theme save failed: {error}"),
    };
}

fn reload_theme(world: &mut World, state: &mut EditorUiState) {
    let Some(path) = state.theme_path.clone() else {
        state.status = "No theme path configured".to_string();
        return;
    };
    state.status = match load_theme(world, &path) {
        Ok(()) => {
            state.theme_signature.clear();
            format!("Theme loaded from {path}")
        }
        Err(error) => format!("Theme load failed: {error}"),
    };
}

fn load_theme(world: &mut World, path: &str) -> Result<(), String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let theme = ignit_ui::UiTheme::from_source(&source, DocumentFormat::from_path(path))?;
    if let Some(mut themes) = world.get_resource_mut::<UiThemes>() {
        themes.named.insert(theme.name.clone(), theme.clone());
        themes.active = theme;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ui::UiComputed;

    #[test]
    fn hex_round_trips_colors() {
        let color = [0.2, 0.4, 0.6, 1.0];
        let hex = format_hex(color);
        let parsed = parse_hex(&hex).unwrap();
        for index in 0..4 {
            assert!((parsed[index] - color[index]).abs() < 0.01);
        }
    }

    #[test]
    fn ui_document_discovery_accepts_supported_formats() {
        for name in [
            "hud.ui.ron",
            "hud.ui.json",
            "hud.ui.toml",
            "hud.ui.yaml",
            "hud.ui.yml",
            "HUD.UI.JSON",
        ] {
            assert!(is_ui_document_path(Path::new(name)), "{name}");
        }
        for name in ["hud.ron", "scene.ron", "hud.ui.txt", "hud.ui"] {
            assert!(!is_ui_document_path(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn property_parsing_uses_the_property_kind() {
        assert_eq!(
            parse_property(&PropertyKind::Bool, "true").unwrap(),
            PropertyValue::Bool(true)
        );
        assert_eq!(
            parse_property(
                &PropertyKind::Number {
                    min: None,
                    max: None,
                    step: 1.0
                },
                "1.5"
            )
            .unwrap(),
            PropertyValue::Number(1.5)
        );
        assert_eq!(
            parse_property(&PropertyKind::choice(["A", "B"]), "1").unwrap(),
            PropertyValue::Choice("B".into())
        );
    }

    #[test]
    fn starter_document_has_a_root_and_content() {
        let document = starter_document(None);
        assert!(!document.document().roots.is_empty());
        assert!(!document.document().roots[0].children.is_empty());
    }

    #[test]
    fn color_picker_swatch_opens_and_edits_background_color() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let root = chrome::build_editor_root(1200.0, 800.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut shell = EditorShell::new();
        let document = shell.open_document(Box::new(starter_document(None)), None);
        let node = shell.outliner().first().expect("starter root").id.clone();
        shell.select_one(node);
        world.insert_resource(shell);
        let mut state = EditorUiState {
            document: Some(document),
            ..Default::default()
        };
        rebuild_inspector(&mut world, &mut state);

        let input_id = format!("{INSPECTOR_INPUT_PREFIX}style.background");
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
        let panel = ui_entity(&world, &color_picker::panel_id(chrome::COLOR_PICKER_PREFIX))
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
                id: format!("{}_red", chrome::COLOR_PICKER_PREFIX).into(),
                value: "0.75".into(),
            }],
        );
        let color = world
            .get_resource::<EditorShell>()
            .unwrap()
            .properties()
            .into_iter()
            .find(|property| property.id == "style.background")
            .and_then(|property| property.value.color())
            .expect("background color");
        assert!((color[0] - 0.75).abs() < 1.0e-6);

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: color_picker::close_id(chrome::COLOR_PICKER_PREFIX).into(),
            }],
        );
        assert!(state.color_picker.is_none());
    }

    #[test]
    fn preview_materializes_and_hit_tests_use_layout_coordinates() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        install_dock_state(&mut dock, None);
        world.insert_resource(dock);
        let root = chrome::build_editor_root(1200.0, 800.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let mut shell = EditorShell::new();
        let document = starter_document(None);
        let document_id = shell.open_document(Box::new(document), None);
        world.insert_resource(shell);

        let preview = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<UiEditorDocument>()
                .unwrap()
                .document()
                .clone()
        };
        let roots = ignit_ui::spawn_document(&mut world, &preview, Some("editor_preview")).unwrap();
        let state = EditorUiState {
            document: Some(document_id),
            preview_roots: roots,
            ..Default::default()
        };
        update_preview_view(&mut world, &state);
        ignit_ui::update(&mut world, &mut text);
        ignit_ui::update(&mut world, &mut text);

        let zoom = world.get_resource::<EditorShell>().unwrap().preview().zoom;
        let forest = world.get_resource::<UiForest>().unwrap();
        let headline = forest.find(&"headline".into()).unwrap();
        let computed = world
            .get_component_store::<UiComputed>()
            .unwrap()
            .get_component(headline.index)
            .copied()
            .unwrap()
            .rect;
        let point = UiPoint::new(
            (computed.x + computed.width * 0.5) * zoom,
            (computed.y + computed.height * 0.5) * zoom,
        );
        assert_eq!(
            hit_test_preview(&world, &state, point, zoom).as_deref(),
            Some("headline")
        );
    }

    #[test]
    fn editor_system_selects_and_adds_nodes_headlessly() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_ecs_bridge::WindowSize(cgmath::Vector2::new(
            1440, 900,
        )));
        world.insert_resource(ignit_ecs_bridge::WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        install_dock_state(&mut dock, None);
        world.insert_resource(dock);
        let root = chrome::build_editor_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let mut shell = EditorShell::new();
        let document_id = shell.open_document(Box::new(starter_document(None)), None);
        world.insert_resource(shell);
        world.insert_resource(EditorUiState {
            document: Some(document_id),
            ..Default::default()
        });

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);
        let state = world.get_resource::<EditorUiState>().unwrap().clone();
        assert!(!state.preview_roots.is_empty());
        assert!(state.outliner_map.len() > 1);
        {
            let forest = world.get_resource::<UiForest>().unwrap();
            assert!(forest.find(&"outliner_row_0".into()).is_some());
        }

        let target = state.outliner_map[1].clone();
        if let Some(mut events) = world.get_resource_mut::<ignit_ecs::Events<UiEvent>>() {
            events.send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: "outliner_row_1".into(),
            });
        }
        EditorUiSystem.run(&mut world);
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary()
                .map(str::to_string),
            Some(target)
        );

        let before = world
            .get_resource::<EditorShell>()
            .unwrap()
            .outliner()
            .len();
        if let Some(mut events) = world.get_resource_mut::<ignit_ecs::Events<UiEvent>>() {
            events.send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: "toolbar_add".into(),
            });
        }
        EditorUiSystem.run(&mut world);
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .outliner()
                .len()
                > before
        );
    }

    #[test]
    fn play_mode_resizes_the_preview_to_the_window() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_ecs_bridge::WindowSize(cgmath::Vector2::new(
            1280, 720,
        )));
        world.insert_resource(ignit_ecs_bridge::WindowScaleFactor(1.0));
        let entity = world.spawn_entity();
        world
            .attach_component(&entity, UiView::new(800.0, 600.0))
            .unwrap();
        let state = EditorUiState {
            preview_roots: vec![entity],
            play_mode: true,
            ..Default::default()
        };
        update_preview_view(&mut world, &state);
        let view = world
            .get_component_store::<UiView>()
            .unwrap()
            .get_component(entity.index)
            .copied()
            .unwrap();
        assert_eq!(view.size, UiSize::new(1280.0, 720.0));
        assert_eq!(view.offset, UiPoint::ZERO);
        assert_eq!(view.order, 20);
    }

    #[test]
    fn escape_exits_play_mode_from_frame_input() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut state = EditorUiState {
            play_mode: true,
            ..Default::default()
        };
        let input = UiInputState {
            keys_pressed: vec![UiKey::Escape],
            ..Default::default()
        };
        handle_shortcuts(&mut world, &mut state, &input);
        assert!(!state.play_mode);
    }

    #[test]
    fn theme_preset_switch_updates_the_active_theme() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        install_default_themes(&mut world);
        let mut state = EditorUiState::default();
        refresh_theme_names(&world, &mut state);
        let light = state
            .theme_names
            .iter()
            .position(|name| name == "light")
            .expect("light preset");
        apply_theme_event(&mut world, &mut state, "theme_active", &light.to_string());
        assert_eq!(
            world.get_resource::<UiThemes>().unwrap().active.name,
            "light"
        );
    }

    #[test]
    fn outliner_rows_draw_tree_guides() {
        let row = chrome::outliner_row(
            "outliner_row_test",
            "label",
            2,
            &[true, false],
            true,
            true,
            false,
        );
        assert_eq!(row.children.len(), 5);
        assert_eq!(
            row.children[0].layout.padding.left,
            ignit_ui::UiLengthPercentage::Length(38.0)
        );
        let root = chrome::outliner_row("outliner_row_root", "root", 0, &[], true, true, false);
        assert_eq!(root.children.len(), 2);
    }

    #[test]
    fn topbar_stays_inside_the_centre_viewport() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_ecs_bridge::WindowSize(cgmath::Vector2::new(
            1440, 900,
        )));
        world.insert_resource(ignit_ecs_bridge::WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        install_dock_state(&mut dock, None);
        world.insert_resource(dock);
        let root = chrome::build_editor_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let mut shell = EditorShell::new();
        let document_id = shell.open_document(Box::new(starter_document(None)), None);
        world.insert_resource(shell);
        world.insert_resource(EditorUiState {
            document: Some(document_id),
            ..Default::default()
        });

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);
        ignit_ui::update(&mut world, &mut text);

        let viewport = *world.get_resource::<UiViewportRect>().expect("viewport");
        let forest = world.get_resource::<UiForest>().unwrap();
        let topbar = forest.find(&chrome::TOPBAR.into()).unwrap();
        let outliner = forest.find(&chrome::OUTLINER.into()).unwrap();
        let inspector = forest.find(&chrome::INSPECTOR.into()).unwrap();
        let computed = world.get_component_store::<UiComputed>().unwrap();
        let topbar = computed.get_component(topbar.index).unwrap().rect;
        let outliner = computed.get_component(outliner.index).unwrap().rect;
        let inspector = computed.get_component(inspector.index).unwrap().rect;
        assert!(topbar.x.abs() < 0.5);
        assert!((topbar.width - 1440.0).abs() < 0.5);
        assert!(topbar.y + topbar.height <= outliner.y + 0.5);
        assert!(topbar.intersect(outliner).is_none());
        assert!(topbar.intersect(inspector).is_none());
        assert!(viewport.y >= topbar.y + topbar.height - 0.5);
    }

    #[test]
    fn open_replaces_the_active_document() {
        let directory = std::env::temp_dir().join(format!(
            "ignit-ui-editor-open-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("opened.ui.ron");
        let mut document = starter_document(None);
        document.save_to(path.to_str().unwrap()).unwrap();

        let mut world = World::new();
        ignit_ui::init(&mut world);
        let root = chrome::build_editor_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut shell = EditorShell::new();
        let old = shell.open_document(Box::new(starter_document(None)), None);
        world.insert_resource(shell);
        let mut state = EditorUiState {
            document: Some(old),
            ..Default::default()
        };

        open_from_path(&mut world, &mut state, path.to_str().unwrap());

        let shell = world.get_resource::<EditorShell>().unwrap();
        let active = shell.active_id().expect("opened document");
        assert_ne!(active, old);
        assert_eq!(shell.document_path(active), Some(path.to_str().unwrap()));
        assert!(state.force_preview);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn close_button_closes_a_clean_document() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_ecs_bridge::WindowSize(cgmath::Vector2::new(
            1440, 900,
        )));
        world.insert_resource(ignit_ecs_bridge::WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        install_dock_state(&mut dock, None);
        world.insert_resource(dock);
        let root = chrome::build_editor_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let mut shell = EditorShell::new();
        let document_id = shell.open_document(Box::new(starter_document(None)), None);
        world.insert_resource(shell);
        world.insert_resource(EditorUiState {
            document: Some(document_id),
            ..Default::default()
        });

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);
        if let Some(mut events) = world.get_resource_mut::<ignit_ecs::Events<UiEvent>>() {
            events.send(UiEvent::Click {
                entity: Entity::new(0, 0),
                id: "toolbar_close".into(),
            });
        }
        EditorUiSystem.run(&mut world);
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .active_id()
                .is_none()
        );
        assert!(
            world
                .get_resource::<EditorUiState>()
                .unwrap()
                .preview_roots
                .is_empty()
        );
    }

    #[test]
    fn outliner_rows_accept_pointer_clicks() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_ecs_bridge::WindowSize(cgmath::Vector2::new(
            1440, 900,
        )));
        world.insert_resource(ignit_ecs_bridge::WindowScaleFactor(1.0));
        let mut dock = UiDockState::default();
        install_dock_state(&mut dock, None);
        world.insert_resource(dock);
        let root = chrome::build_editor_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let mut shell = EditorShell::new();
        let document_id = shell.open_document(Box::new(starter_document(None)), None);
        world.insert_resource(shell);
        world.insert_resource(EditorUiState {
            document: Some(document_id),
            ..Default::default()
        });

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);
        ignit_ui::update(&mut world, &mut text);
        let state = world.get_resource::<EditorUiState>().unwrap().clone();
        let target = state.outliner_map[1].clone();
        let row = {
            let forest = world.get_resource::<UiForest>().unwrap();
            let entity = forest.find(&"outliner_row_1".into()).unwrap();
            let computed = world.get_component_store::<UiComputed>().unwrap();
            computed.get_component(entity.index).unwrap().rect
        };
        let point = UiPoint::new(row.x + row.width * 0.5, row.y + row.height * 0.5);

        let mut press = world
            .get_resource::<ignit_ui::UiInputState>()
            .map(|input| (*input).clone())
            .unwrap_or_default();
        press.pointer = point;
        press.primary_pressed = true;
        press.primary_down = true;
        world.insert_resource(press);
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);

        let mut release = world
            .get_resource::<ignit_ui::UiInputState>()
            .map(|input| (*input).clone())
            .unwrap_or_default();
        release.pointer = point;
        release.primary_pressed = false;
        release.primary_down = false;
        release.primary_released = true;
        world.insert_resource(release);
        ignit_ui::update(&mut world, &mut text);
        EditorUiSystem.run(&mut world);

        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary()
                .map(str::to_string),
            Some(target)
        );
    }
}
