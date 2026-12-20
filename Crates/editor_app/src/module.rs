//! Unified editor module: one shell, one chrome, and a document-aware centre.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use ignit_app::{Module, RenderSettings, UiSystem};
use ignit_debug_render::DebugToggleState;
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{ActiveCamera, CursorGrabState, EngineEvent, EngineEvents};
use ignit_editor::{
    Diagnostic, DocumentId, EditorCommand, EditorDocument, EditorProject, EditorShell,
    PropertyDescriptor, PropertyKind, Selection,
};
use ignit_procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
};
use ignit_scene_editor::{
    ModelPreviewData, SceneEditorDocument, SceneTransformTool, SceneViewport, ViewportPick,
    inspect_model,
};
use ignit_ui::{
    FLOATING_VIEWPORT_BODY, UiBuilder, UiColor, UiDirty, UiDockAxis, UiDockLayout, UiDockNode,
    UiDockSide, UiDockState, UiDocument, UiDocumentNode, UiEdges, UiEvent, UiForest, UiFrameInput,
    UiHandle, UiId, UiInputCapture, UiInputState, UiKey, UiLayout, UiMenu, UiMenuBar, UiMenuItem,
    UiNotification, UiNotificationSeverity, UiNotifications, UiPoint, UiRect, UiSize, UiStyle,
    UiText, UiTextStyle, UiThemes, UiView, UiViewportRect,
};
use ignit_ui_editor::UiEditorDocument;
use ignit_ui_editor::canvas::{self, CanvasDrag};
use ignit_ui_editor::chrome;
use winit::keyboard::KeyCode;

const ROOT: &str = "editor_app_root";
const TOPBAR: &str = "editor_app_topbar";
const OUTLINER: &str = "editor_app_outliner";
const OUTLINER_BODY: &str = "editor_app_outliner_body";
const INSPECTOR_BODY: &str = "editor_app_inspector_body";
const OUTLINER_LIST: &str = "editor_app_outliner_list";
const INSPECTOR_LIST: &str = "editor_app_inspector_list";
const SELECTION_MARKER: &str = "editor_app_selection_marker";
const STATUS: &str = "editor_app_status";
const MENU_BAR: &str = "editor_app_menu";
const HELP_SHORTCUTS: &str = "editor_app_help_shortcuts";
const HELP_ABOUT: &str = "editor_app_help_about";
const TAB_PREFIX: &str = "editor_app_tab_";
const OUTLINER_PREFIX: &str = "editor_app_outliner_";
const INSPECTOR_PREFIX: &str = "editor_app_inspector_";
const UI_PREVIEW: &str = "editor_app_ui_preview";
const MODEL_PREVIEW: &str = "editor_app_model_preview";
const MODEL_PREVIEW_CONTENT: &str = "editor_app_model_preview_content";
const MODEL_PREVIEW_SUMMARY: &str = "editor_app_preview_summary";
const MODEL_PREVIEW_MATERIALS: &str = "editor_app_preview_materials";
const PREVIEW_IMPORT_PATH: &str = "editor_app_preview_import_path";
const PREVIEW_TARGET_EXTENT: &str = "editor_app_preview_target_extent";
const PREVIEW_WIREFRAME: &str = "editor_app_preview_wireframe";
const PREVIEW_MATERIAL_PREFIX: &str = "editor_app_preview_material_";
const DEBUG_ROOT: &str = "debug_next_root";
const MOBILE_ROOT: &str = "editor_app_mobile_root";
const MOBILE_TOGGLE: &str = "editor_app_mobile_toggle";

/// Debug panels hosted by the editor.
///
/// The standalone ECS debug panel duplicates the document Outliner and
/// Inspector, so the editor keeps a single document-backed hierarchy panel
/// instead of adopting that runtime inspector as well.
const EDITOR_DEBUG_PANELS: [&str; 6] = [
    ignit_debug_ui::EDITOR_PANEL_IDS[0],
    ignit_debug_ui::EDITOR_PANEL_IDS[1],
    ignit_debug_ui::EDITOR_PANEL_IDS[2],
    ignit_debug_ui::EDITOR_PANEL_IDS[3],
    ignit_debug_ui::EDITOR_PANEL_IDS[5],
    ignit_debug_ui::EDITOR_PANEL_IDS[6],
];

/// Configuration for the unified editor application.
#[derive(Clone, Debug)]
pub struct EditorAppSettings {
    /// Project title shown in the editor shell.
    pub title: String,
    /// Scene document to open at startup; `None` starts with a starter scene.
    pub scene_path: Option<String>,
    /// UI document to open at startup; `None` starts with a starter UI
    /// document.
    pub ui_path: Option<String>,
    /// Dock layout file to restore and persist; `None` disables persistence.
    pub layout_path: Option<String>,
    /// Initial UI view width in logical pixels.
    pub view_width: f32,
    /// Initial UI view height in logical pixels.
    pub view_height: f32,
    /// Key that shows or hides the editor overlay. `None` keeps it always on.
    pub toggle_key: Option<KeyCode>,
    /// Whether the editor starts visible.
    pub start_visible: bool,
    /// Show and hide the regular debug overlay with the editor.
    pub manage_debug_ui: bool,
}

impl Default for EditorAppSettings {
    fn default() -> Self {
        Self {
            title: "Ignit Editor".to_string(),
            scene_path: Some("Assets/Scenes/scene_demo.ron".to_string()),
            ui_path: Some("Assets/Scenes/editor_demo.ui.ron".to_string()),
            layout_path: Some("editor_app_layout.ron".to_string()),
            view_width: 1440.0,
            view_height: 900.0,
            toggle_key: None,
            start_visible: true,
            manage_debug_ui: false,
        }
    }
}

/// Persistent per-frame editor state.
#[derive(Clone, Debug)]
pub struct EditorAppState {
    /// The scene document opened in the shared editor shell.
    pub scene_document: DocumentId,
    /// The UI document opened in the shared editor shell.
    pub ui_document: DocumentId,
    /// The reusable 3D scene viewport used while a scene document is active.
    pub scene_view: SceneViewport,
    ui_roots: Vec<Entity>,
    ui_revision: u64,
    ui_drag: Option<CanvasDrag>,
    ui_pan: Option<UiPoint>,
    outliner_revision: u64,
    outliner_document: Option<DocumentId>,
    outliner_selection: Option<String>,
    outliner_map: Vec<String>,
    inspector_signature: String,
    inspector_kinds: HashMap<String, PropertyKind>,
    tabs_signature: String,
    status: String,
    /// Whether the editor chrome is currently shown.
    pub visible: bool,
    toggle_was_pressed: bool,
    saved_camera: Option<Entity>,
    saved_camera_aspect: Option<f32>,
    debug_docked: bool,
    restore_grab: Option<bool>,
    saved_render: Option<(f32, bool)>,
    preview_path: Option<String>,
    preview_error: Option<String>,
    preview_data: Option<ModelPreviewData>,
    preview_selected_material: usize,
    preview_summary_signature: String,
    preview_materials_signature: String,
    preview_fields_key: String,
    preview_import_path: String,
    preview_target_extent: String,
}

impl Default for EditorAppState {
    fn default() -> Self {
        Self {
            scene_document: DocumentId::default(),
            ui_document: DocumentId::default(),
            scene_view: SceneViewport::default(),
            ui_roots: Vec::new(),
            ui_revision: u64::MAX,
            ui_drag: None,
            ui_pan: None,
            outliner_revision: u64::MAX,
            outliner_document: None,
            outliner_selection: None,
            outliner_map: Vec::new(),
            inspector_signature: String::new(),
            inspector_kinds: HashMap::new(),
            tabs_signature: String::new(),
            status: "Ready".to_string(),
            visible: true,
            toggle_was_pressed: false,
            saved_camera: None,
            saved_camera_aspect: None,
            debug_docked: false,
            restore_grab: None,
            saved_render: None,
            preview_path: None,
            preview_error: None,
            preview_data: None,
            preview_selected_material: 0,
            preview_summary_signature: String::new(),
            preview_materials_signature: String::new(),
            preview_fields_key: String::new(),
            preview_import_path: "Models/Model.glb".to_string(),
            preview_target_extent: "2.0".to_string(),
        }
    }
}

/// Module hosting the unified editor.
pub struct EditorAppModule {
    settings: EditorAppSettings,
}

impl EditorAppModule {
    /// Creates the unified editor module with the given settings.
    ///
    /// ```no_run
    /// use ignit_app::App;
    /// use ignit_editor_app::{EditorAppModule, EditorAppSettings};
    ///
    /// let app = App::new().add_module(EditorAppModule::new(EditorAppSettings::default()));
    /// # drop(app);
    /// ```
    pub fn new(settings: EditorAppSettings) -> Self {
        Self { settings }
    }
}

impl Module for EditorAppModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn ignit_ecs::System>> {
        ignit_ui::init(ecs);
        install_themes(ecs);

        let (scene_document, scene_status) = load_scene(ecs, self.settings.scene_path.as_deref());
        let (ui_document, ui_status) = load_ui(ecs, self.settings.ui_path.as_deref());

        let mut shell = EditorShell::new();
        let scene_id =
            shell.open_document(Box::new(scene_document), self.settings.scene_path.clone());
        let ui_id = shell.open_document(Box::new(ui_document), self.settings.ui_path.clone());
        let _ = shell.activate(scene_id);
        shell.set_project(EditorProject::new(self.settings.title.clone(), "."));
        shell.sync_project_documents();
        shell.push_diagnostic(Diagnostic::info(scene_status.clone()));
        shell.push_diagnostic(Diagnostic::info(ui_status.clone()));
        ecs.insert_resource(shell);

        let debug_docked = self.settings.manage_debug_ui && debug_panels_present(ecs);
        if let Some(mut dock) = ecs.get_resource_mut::<UiDockState>() {
            dock.enabled = self.settings.start_visible;
            dock.floating_viewport = true;
            dock.layout = default_layout();
            dock.host = Some(ROOT.into());
            dock.top_inset = 44.0;
            let layout_path = self
                .settings
                .layout_path
                .as_deref()
                .map(|path| mode_layout_path(path, self.settings.start_visible));
            dock.persist_path = layout_path.clone();
            if let Some(path) = &layout_path {
                dock.restore(path);
            }
            let keep = editor_window_ids(debug_docked);
            if dock.layout.prune_windows(&keep) {
                let layout = dock.layout.clone();
                dock.set_layout(layout);
            }
        }

        let root = build_root(
            self.settings.view_width.max(1.0),
            self.settings.view_height.max(1.0),
        );
        let mobile = is_mobile().then(|| {
            build_mobile_root(
                self.settings.view_width.max(1.0),
                self.settings.view_height.max(1.0),
            )
        });
        let mut builder = UiBuilder::new().root(root);
        if let Some(mobile) = mobile {
            builder = builder.root(mobile);
        }
        builder.build(ecs).expect("editor chrome should build");
        ecs.insert_resource(UiMenuBar::new(MENU_BAR, editor_menus()));

        if debug_docked {
            adopt_debug_panels(ecs);
            install_docked_debug_state(ecs, self.settings.start_visible);
            sync_docked_panel_flags(ecs);
        }
        close_orphaned_windows(ecs, debug_docked);

        let saved_camera = ecs.get_resource::<ActiveCamera>().map(|active| active.0);
        let saved_camera_aspect = saved_camera.and_then(|camera| camera_aspect(ecs, camera));
        if !self.settings.start_visible {
            set_node_visible(ecs, ROOT, false);
            set_node_visible(ecs, MOBILE_ROOT, true);
            ecs.insert_resource(UiViewportRect::default());
        }

        ecs.insert_resource(EditorAppState {
            scene_document: scene_id,
            ui_document: ui_id,
            status: format!("{scene_status} · {ui_status}"),
            visible: self.settings.start_visible,
            debug_docked,
            saved_camera,
            saved_camera_aspect,
            ..Default::default()
        });
        if self.settings.start_visible {
            let mut state = ecs
                .get_resource::<EditorAppState>()
                .map(|state| (*state).clone())
                .unwrap_or_default();
            set_editor_visible(ecs, &mut state, true);
            ecs.insert_resource(state);
        }
        Vec::new()
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(EditorAppSystem {
            toggle_key: self.settings.toggle_key,
        })]
    }
}

struct EditorAppSystem {
    toggle_key: Option<KeyCode>,
}

impl UiSystem for EditorAppSystem {
    fn name(&self) -> &str {
        "ignit-editor-app"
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
            .get_resource::<EditorAppState>()
            .map(|state| (*state).clone())
            .unwrap_or_default();

        if let Some(key) = self.toggle_key
            && let Some(function) = function_key_number(key)
        {
            let key = UiKey::Function(function);
            let modifiers_empty = input.modifiers.is_empty();
            let pressed = input.key_down(key);
            if input.key_pressed(key) && !state.toggle_was_pressed && modifiers_empty {
                let next = !state.visible;
                set_editor_visible(world, &mut state, next);
            }
            state.toggle_was_pressed = pressed;
        }
        if !state.visible {
            let mobile_requested = events.iter().any(
                |event| matches!(event, UiEvent::Click { id, .. } if id.as_str() == MOBILE_TOGGLE),
            );
            if mobile_requested {
                set_editor_visible(world, &mut state, true);
            } else {
                if let Some(mut dock) = world.get_resource_mut::<UiDockState>() {
                    dock.enabled = false;
                }
                set_node_visible(world, ROOT, false);
                set_node_visible(world, MOBILE_ROOT, true);
                if state.debug_docked {
                    hide_debug_root(world);
                }
                set_debug_layer(world, false);
                world.insert_resource(UiViewportRect::default());
                world.insert_resource(state);
                return;
            }
        }
        if state.debug_docked {
            hide_debug_root(world);
            close_hidden_docked_panels(world);
            handle_panel_shortcuts(world, &mut state, &input);
        } else {
            let debug_visible = world
                .get_resource::<ignit_debug_ui::state::DebugUiState>()
                .is_some_and(|debug| debug.visible || debug.next_visible);
            set_debug_layer(world, debug_visible);
        }

        handle_shortcuts(world, &mut state, &input);
        ignit_ui::menu::update(world);
        if input.key_pressed(UiKey::Escape)
            && !state.scene_view.is_flying()
            && !state.scene_view.is_transforming()
        {
            set_modal_visible(world, HELP_SHORTCUTS, false);
            set_modal_visible(world, HELP_ABOUT, false);
        }
        handle_events(world, &mut state, &events);
        let interacting = state.ui_drag.is_some() || state.ui_pan.is_some();
        handle_viewport(world, &mut state, &input);
        sync_center(world, &mut state);
        sync_model_preview(world, &mut state);
        rebuild_outliner(world, &mut state);
        rebuild_inspector(world, &mut state);
        update_tabs(world, &mut state);
        update_toolbar(world, &state);

        if input.primary_released {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.commit_pending("Edit");
            }
            if interacting {
                state.inspector_signature.clear();
                rebuild_inspector(world, &mut state);
            }
        }
        world.insert_resource(state);
    }
}

fn install_themes(ecs: &mut World) {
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

fn notify(
    world: &mut World,
    severity: UiNotificationSeverity,
    title: &str,
    message: impl Into<String>,
    key: &str,
) {
    let message = message.into();
    match severity {
        UiNotificationSeverity::Warning => log::warn!("{title}: {message}"),
        UiNotificationSeverity::Critical => log::error!("{title}: {message}"),
        _ => {}
    }
    let Some(mut notifications) = world.get_resource_mut::<UiNotifications>() else {
        return;
    };
    let mut notification = UiNotification::new(severity, title, message);
    notification.key = Some(key.to_string());
    notifications.post(notification);
}

fn debug_panels_present(world: &World) -> bool {
    let Some(forest) = world.get_resource::<UiForest>() else {
        return false;
    };
    ignit_debug_ui::EDITOR_PANEL_IDS
        .iter()
        .all(|id| forest.find(&(*id).into()).is_some())
}

/// Moves the debug panel windows from the debug root into the editor root so
/// the editor dock can own them.
fn adopt_debug_panels(world: &mut World) {
    let Some(host) = ui_entity(world, ROOT) else {
        return;
    };
    for id in EDITOR_DEBUG_PANELS {
        let Some(entity) = ui_entity(world, id) else {
            continue;
        };
        let old_parent = {
            let nodes = world.get_component_store::<ignit_ui::UiNode>();
            nodes
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .and_then(|node| node.parent)
        };
        if let Some(store) = world.get_component_store_mut::<ignit_ui::UiNode>() {
            let store = store.get_mut_store();
            if let Some(old) = old_parent
                && let Some(parent) = store.get_component_mut(old.index)
            {
                parent.children.retain(|child| *child != entity);
            }
            if let Some(node) = store.get_component_mut(entity.index) {
                node.parent = Some(host);
            }
            if let Some(parent) = store.get_component_mut(host.index)
                && !parent.children.contains(&entity)
            {
                parent.children.push(entity);
            }
        }
    }
}

fn function_key_number(key: KeyCode) -> Option<u8> {
    match key {
        KeyCode::F1 => Some(1),
        KeyCode::F2 => Some(2),
        KeyCode::F3 => Some(3),
        KeyCode::F4 => Some(4),
        KeyCode::F5 => Some(5),
        KeyCode::F6 => Some(6),
        KeyCode::F7 => Some(7),
        KeyCode::F8 => Some(8),
        KeyCode::F9 => Some(9),
        KeyCode::F10 => Some(10),
        KeyCode::F11 => Some(11),
        KeyCode::F12 => Some(12),
        _ => None,
    }
}

fn handle_panel_shortcuts(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    const FUNCTIONS: [u8; 6] = [2, 3, 4, 5, 7, 10];
    if !input.modifiers.is_empty() {
        return;
    }
    for (index, function) in FUNCTIONS.into_iter().enumerate() {
        if input.key_pressed(UiKey::Function(function)) {
            toggle_debug_panel(world, state, index);
        }
    }
}

fn toggle_debug_panel(world: &mut World, state: &mut EditorAppState, index: usize) {
    let Some(panel) = EDITOR_DEBUG_PANELS.get(index) else {
        return;
    };
    let window = UiId::from(*panel);
    // A floating panel is open while absent from the dock tree, so the debug
    // state is authoritative here. Layout containment only describes panels
    // that are currently docked.
    let open = debug_panel_id(index).is_some_and(|panel_id| {
        world
            .get_resource::<ignit_debug_ui::state::DebugUiState>()
            .is_some_and(|debug| debug.next_panels[panel_id.index()])
    });
    if open {
        hide_debug_panel(world, state, index, &window, panel);
    } else {
        show_debug_panel(world, state, index);
    }
}

/// Debug-state slot for an index into [`EDITOR_DEBUG_PANELS`].
///
/// The editor orders its panels Performance, Console, Rendering, Animation,
/// Pipeline, Audio, but `PanelId`'s slots are Performance, ECS, Console,
/// Rendering, Animation, Pipeline. Using the editor index directly toggled a
/// different window. The editor omits the runtime ECS panel because the
/// document Outliner and Inspector already cover scene editing.
fn debug_panel_id(index: usize) -> Option<ignit_debug_ui::state::PanelId> {
    use ignit_debug_ui::state::PanelId;

    match index {
        0 => Some(PanelId::Performance),
        1 => Some(PanelId::Console),
        2 => Some(PanelId::Rendering),
        3 => Some(PanelId::Animation),
        4 => Some(PanelId::Pipeline),
        5 => Some(PanelId::Audio),
        _ => None,
    }
}

fn hide_debug_panel(
    world: &mut World,
    state: &mut EditorAppState,
    index: usize,
    window: &UiId,
    panel: &str,
) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let mut layout = dock.layout.clone();
    if !layout.remove_window(window) {
        return;
    }
    dock.set_layout(layout);
    drop(dock);
    if let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>()
        && let Some(panel_id) = debug_panel_id(index)
    {
        debug.next_panels[panel_id.index()] = false;
    }
    state.status = format!("Closed {panel}");
}

fn show_debug_panel(world: &mut World, state: &mut EditorAppState, index: usize) {
    let Some(panel) = EDITOR_DEBUG_PANELS.get(index) else {
        return;
    };
    let window = UiId::from(*panel);
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let mut layout = dock.layout.clone();
    // A pinned window keeps its floating placement. Docking it again because
    // it is missing from the tree would undo the user's lock.
    if !layout.contains(&window) && !layout.is_locked(&window) {
        let debug_ids: HashSet<UiId> = EDITOR_DEBUG_PANELS
            .iter()
            .map(|id| UiId::from(*id))
            .collect();
        let anchor = dock
            .regions
            .leaves
            .iter()
            .find(|leaf| leaf.tabs.iter().any(|tab| debug_ids.contains(tab)))
            .map(|leaf| leaf.path.clone());
        let added = match anchor {
            Some(path) => layout.add_tab(&path, window.clone()).is_ok(),
            None => {
                layout
                    .dock_into_viewport(window.clone(), UiDockSide::Bottom)
                    .is_ok()
                    || layout.dock_root(window.clone(), UiDockSide::Right).is_ok()
            }
        };
        if !added {
            return;
        }
    }
    layout.focus_window(&window);
    dock.set_layout(layout);
    drop(dock);
    if let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>()
        && let Some(panel_id) = debug_panel_id(index)
    {
        debug.next_visible = true;
        debug.visible = true;
        debug.next_panels[panel_id.index()] = true;
    }
    hide_debug_root(world);
    state.status = format!("Opened {panel}");
}

fn install_docked_debug_state(world: &mut World, visible: bool) {
    if let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>() {
        debug.next_visible = visible;
        debug.visible = visible;
        debug.help_visible = false;
        debug.root_managed = true;
    }
    hide_debug_root(world);
}

/// Mirrors the docked windows into the debug UI's panel flags.
///
/// A docked panel is shown by the dock, but the debug UI still skips its
/// content refresh while the panel's `next_panels` flag is off. The dock owns
/// window visibility, so the flags have to follow the restored layout instead
/// of the debug UI's own defaults: a saved panel must be flagged open so it is
/// populated on the first frame, and a panel that is not part of the layout
/// must stay closed. Panels the user drags out of the dock afterwards keep
/// their flag and float, as before.
fn sync_docked_panel_flags(world: &mut World) {
    let open: [bool; ignit_debug_ui::state::PANEL_COUNT] = {
        let Some(dock) = world.get_resource::<UiDockState>() else {
            return;
        };
        let mut open = [false; ignit_debug_ui::state::PANEL_COUNT];
        for (index, id) in EDITOR_DEBUG_PANELS.iter().enumerate() {
            let Some(panel) = debug_panel_id(index) else {
                continue;
            };
            open[panel.index()] = dock.layout.contains(&UiId::from(*id));
        }
        open
    };
    let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>() else {
        return;
    };
    debug.next_panels = open;
}

/// Removes docked panels the debug UI has switched off.
///
/// The panel title bars keep their close button while a single panel is docked,
/// and the debug UI only clears its own flag for it. Without this the dock
/// would keep showing the window while its content refresh stops.
fn close_hidden_docked_panels(world: &mut World) {
    let hidden: Vec<UiId> = {
        let (Some(dock), Some(debug)) = (
            world.get_resource::<UiDockState>(),
            world.get_resource::<ignit_debug_ui::state::DebugUiState>(),
        ) else {
            return;
        };
        EDITOR_DEBUG_PANELS
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                debug_panel_id(*index).is_some_and(|panel| !debug.next_panels[panel.index()])
            })
            .map(|(_, id)| UiId::from(*id))
            .filter(|id| dock.layout.contains(id))
            .collect()
    };
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let mut layout = dock.layout.clone();
    let mut changed = false;
    for id in hidden {
        changed |= layout.remove_window(&id);
    }
    if changed {
        dock.set_layout(layout);
    }
}

fn hide_debug_root(world: &mut World) {
    set_node_visible(world, DEBUG_ROOT, false);
}

fn load_scene(ecs: &mut World, path: Option<&str>) -> (SceneEditorDocument, String) {
    match path {
        Some(path) if path_exists(path) => match SceneEditorDocument::load(path) {
            Ok(document) => (document, format!("Opened {path}")),
            Err(error) => {
                notify(
                    ecs,
                    UiNotificationSeverity::Warning,
                    "Scene load failed",
                    format!("{path}: {error}. Using the starter scene."),
                    "editor-scene-load",
                );
                (
                    starter_scene(),
                    format!("Could not open {path}: {error}. Using starter scene."),
                )
            }
        },
        Some(path) => (starter_scene(), format!("New scene at {path}")),
        None => (starter_scene(), "Starter scene".to_string()),
    }
}

fn load_ui(ecs: &mut World, path: Option<&str>) -> (UiEditorDocument, String) {
    match path {
        Some(path) if path_exists(path) => match UiEditorDocument::load(path) {
            Ok(document) => (document, format!("Opened {path}")),
            Err(error) => {
                notify(
                    ecs,
                    UiNotificationSeverity::Warning,
                    "UI document load failed",
                    format!("{path}: {error}. Using the starter screen."),
                    "editor-ui-load",
                );
                (
                    starter_ui(),
                    format!("Could not open {path}: {error}. Using starter screen."),
                )
            }
        },
        Some(path) => (starter_ui(), format!("New UI document at {path}")),
        None => (starter_ui(), "Starter screen".to_string()),
    }
}

fn editor_window_ids(debug_docked: bool) -> HashSet<UiId> {
    let mut keep: HashSet<UiId> = [UiId::from(OUTLINER), UiId::from(MODEL_PREVIEW)]
        .into_iter()
        .collect();
    if debug_docked {
        keep.extend(EDITOR_DEBUG_PANELS.iter().map(|id| UiId::from(*id)));
    }
    keep
}

/// Hides editor windows that a restored layout does not contain.
///
/// Only the dock layout persists across runs. Windows are rebuilt with their
/// default open state, so a panel closed in an earlier session would otherwise
/// float over the editor at its default size instead of staying closed.
fn close_orphaned_windows(world: &mut World, debug_docked: bool) {
    let orphaned: Vec<UiId> = {
        let Some(dock) = world.get_resource::<UiDockState>() else {
            return;
        };
        editor_window_ids(debug_docked)
            .into_iter()
            .filter(|id| !dock.layout.contains(id) && !dock.layout.is_locked(id))
            .collect()
    };
    for id in orphaned {
        let Some(entity) = ui_entity(world, id.as_str()) else {
            continue;
        };
        if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>()
            && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::FloatingWindow { open, .. } = &mut widget.spec
        {
            *open = false;
        }
        set_node_visible(world, id.as_str(), false);
    }
}

fn mode_layout_path(base: &str, standalone: bool) -> String {
    let suffix = if standalone { "standalone" } else { "overlay" };
    match base.rsplit_once('.') {
        Some((stem, extension)) => format!("{stem}.{suffix}.{extension}"),
        None => format!("{base}.{suffix}"),
    }
}

fn default_layout() -> UiDockLayout {
    UiDockLayout::new(UiDockNode::split_with(
        UiDockAxis::Horizontal,
        0.3,
        UiDockNode::tabs([OUTLINER]),
        UiDockNode::viewport(),
    ))
}

fn editor_menus() -> Vec<UiMenu> {
    vec![
        UiMenu {
            title: "File".to_string(),
            items: vec![
                UiMenuItem::action("Save", "editor.save").shortcut("Ctrl+S"),
                UiMenuItem::action("Save All", "editor.save_all"),
                UiMenuItem::action("Reload Active", "editor.reload"),
                UiMenuItem::action("Close Active", "editor.close"),
                UiMenuItem::action("Exit", "editor.exit"),
            ],
        },
        UiMenu {
            title: "Edit".to_string(),
            items: vec![
                UiMenuItem::action("Undo", "editor.undo").shortcut("Ctrl+Z"),
                UiMenuItem::action("Redo", "editor.redo").shortcut("Ctrl+Y"),
                UiMenuItem::action("Add Item", "editor.add"),
                UiMenuItem::action("Delete", "editor.delete").shortcut("Del"),
                UiMenuItem::action("Duplicate", "editor.duplicate"),
            ],
        },
        UiMenu {
            title: "Scene".to_string(),
            items: vec![
                UiMenuItem::action("Add Entity", "editor.add"),
                UiMenuItem::action("Focus Selection", "editor.focus").shortcut("F"),
                UiMenuItem::action("Isolate Selection", "scene.isolate").shortcut("P"),
                UiMenuItem::action("Move Tool", "scene.tool.move").shortcut("1"),
                UiMenuItem::action("Rotate Tool", "scene.tool.rotate").shortcut("2"),
                UiMenuItem::action("Scale Tool", "scene.tool.scale").shortcut("3"),
            ],
        },
        UiMenu {
            title: "View".to_string(),
            items: vec![
                UiMenuItem::action("Viewport", "view.viewport"),
                UiMenuItem::action("Float Viewport", "view.viewport_float"),
                UiMenuItem::action("Reset Layout", "view.reset_layout"),
                UiMenuItem::action("Scene Panel", "view.outliner"),
                UiMenuItem::action("Model Preview", "view.model_preview"),
                UiMenuItem::action("Free-flight Camera", "view.fly").shortcut("G"),
                UiMenuItem::submenu(
                    "Debug Panels",
                    vec![
                        UiMenuItem::action("Performance", "view.performance").shortcut("F2"),
                        UiMenuItem::action("Console", "view.console").shortcut("F3"),
                        UiMenuItem::action("Rendering", "view.rendering").shortcut("F4"),
                        UiMenuItem::action("Animation", "view.animation").shortcut("F5"),
                        UiMenuItem::action("Pipeline", "view.pipeline").shortcut("F7"),
                        UiMenuItem::action("Audio", "view.audio").shortcut("F10"),
                    ],
                ),
            ],
        },
        UiMenu {
            title: "Help".to_string(),
            items: vec![
                UiMenuItem::action("Shortcuts", "editor.help.shortcuts"),
                UiMenuItem::action("About", "editor.help.about"),
            ],
        },
    ]
}

fn help_dialog(id: &str, title: &str, lines: &[(&str, &str)]) -> UiDocumentNode {
    let mut body = UiDocumentNode::new(format!("{id}_body"))
        .layout(UiLayout::column().width_full().gap(6.0))
        .style(UiStyle::default());
    for (index, (label, value)) in lines.iter().enumerate() {
        body = body.child(
            UiDocumentNode::new(format!("{id}_line_{index}"))
                .layout(UiLayout::row().width_full().gap(12.0).shrink(0.0))
                .child(
                    UiDocumentNode::new(format!("{id}_line_{index}_key"))
                        .layout(UiLayout::default().width(150.0).shrink(0.0))
                        .text(*label)
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            color: UiColor::token("accent"),
                            ..Default::default()
                        })),
                )
                .child(
                    UiDocumentNode::new(format!("{id}_line_{index}_text"))
                        .layout(UiLayout::default().grow())
                        .text(*value)
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            wrap: ignit_ui::UiTextWrap::Word,
                            ..Default::default()
                        })),
                ),
        );
    }
    UiDocumentNode::new(id)
        .layout(
            UiLayout::column()
                .absolute()
                .size(560.0, 380.0)
                .padding(20.0)
                .gap(12.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Modal { open: false })
        .style(UiStyle::default().class("panel").visible(false))
        .child(
            UiDocumentNode::new(format!("{id}_title"))
                .text(title)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 20.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(body)
        .child(chrome::button(format!("{id}_close"), "Close"))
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
        .child(
            UiDocumentNode::new(MENU_BAR).layout(UiLayout::row().height(28.0).gap(2.0).shrink(0.0)),
        )
        .child(chrome::button("editor_app_tool_move", "Move"))
        .child(chrome::button("editor_app_tool_rotate", "Rotate"))
        .child(chrome::button("editor_app_tool_scale", "Scale"))
        .child(chrome::button("editor_app_open_model_preview", "Preview"))
        .child(chrome::button(format!("{TAB_PREFIX}0"), "Scene"))
        .child(chrome::button(format!("{TAB_PREFIX}1"), "UI"))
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

    let outliner_children = UiDocumentNode::new(OUTLINER_LIST)
        .layout(UiLayout::column().width_full().gap(0.0).shrink(0.0));
    let inspector_children = UiDocumentNode::new(INSPECTOR_LIST)
        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0));
    let outliner_body = UiDocumentNode::new(OUTLINER_BODY)
        .layout(
            UiLayout::row()
                .width_full()
                .height_full()
                .gap(8.0)
                .align_items(ignit_ui::UiAlign::Start)
                .shrink(1.0),
        )
        .child(
            UiDocumentNode::new("editor_app_outliner_column")
                .layout(UiLayout::column().height_full().grow().gap(2.0).shrink(1.0))
                .scroll()
                .child(outliner_children),
        )
        .child(
            UiDocumentNode::new(INSPECTOR_BODY)
                .layout(UiLayout::column().height_full().grow().gap(2.0).shrink(1.0))
                .scroll()
                .child(inspector_children),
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
        .child(
            UiDocumentNode::new(OUTLINER)
                .layout(
                    UiLayout::default()
                        .width(420.0)
                        .height(620.0)
                        .absolute()
                        .inset(UiEdges {
                            left: ignit_ui::UiDimension::Length(0.0),
                            right: ignit_ui::UiDimension::Auto,
                            top: ignit_ui::UiDimension::Length(0.0),
                            bottom: ignit_ui::UiDimension::Auto,
                        }),
                )
                .widget(ignit_ui::UiWidgetSpec::FloatingWindow {
                    title: "Scene".to_string(),
                    open: true,
                })
                .style(UiStyle::default().class("panel"))
                .child(
                    UiDocumentNode::new(format!("{OUTLINER_BODY}_frame"))
                        .layout(
                            UiLayout::column()
                                .width_full()
                                .height_full()
                                .padding_edges(UiEdges {
                                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                                    top: ignit_ui::UiLengthPercentage::Length(36.0),
                                    bottom: ignit_ui::UiLengthPercentage::Length(8.0),
                                })
                                .gap(4.0),
                        )
                        .child(outliner_body),
                ),
        )
        .child(chrome::panel(
            MODEL_PREVIEW,
            "Model Preview",
            MODEL_PREVIEW_CONTENT,
            build_model_preview_content(),
            380.0,
            660.0,
        ))
        .child(help_dialog(
            HELP_SHORTCUTS,
            "Keyboard shortcuts",
            &[
                ("F1", "Show or hide the editor"),
                (
                    "F2 – F5, F7, F10",
                    "Toggle the Performance, Console, Rendering, Animation, Pipeline and Audio panels",
                ),
                (
                    "`",
                    "Open or close the searchable Quick Settings menu for all debug overlays",
                ),
                (
                    "L1+R1",
                    "Open or close Quick Settings with a controller",
                ),
                ("Ctrl+S", "Save the active document"),
                ("Ctrl+Z / Ctrl+Y", "Undo or redo"),
                ("Delete", "Delete the selected item"),
                ("F", "Focus the selected scene entity"),
                ("P", "Isolate the selected entity or model"),
                (
                    "1 / 2 / 3",
                    "Select the Move, Rotate, or Scale transform tool",
                ),
                (
                    "G / R / S",
                    "Grab, rotate, or scale the selected object; press X/Y/Z for an axis, Shift+X/Y/Z for a plane, type a number, then Enter",
                ),
                (
                    "G (nothing selected)",
                    "Toggle the free-flight scene camera (WASD/QE, Shift boost)",
                ),
                ("Esc", "Cancel a transform, leave free-flight, close menus and dialogs"),
            ],
        ))
        .child(help_dialog(
            HELP_ABOUT,
            "About Ignit Editor",
            &[
                ("Engine", "Ignit — a cross-platform real-time 3D engine"),
                ("Editor", "Unified scene and UI editor"),
                ("Docs", "See docs/editor/README.md"),
                ("Panels", "View → Debug Panels, or press F2 – F7 or F10"),
            ],
        ));
    root.view = Some(UiView {
        size: UiSize::new(view_width.max(1.0), view_height.max(1.0)),
        order: 10,
        ..Default::default()
    });
    root
}

fn is_mobile() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Builds the dockable model and material preview panel body.
fn build_model_preview_content() -> UiDocumentNode {
    let summary = UiDocumentNode::new(MODEL_PREVIEW_SUMMARY)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0))
        .text("Select a glTF model to inspect its asset and materials.")
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::Word,
            ..Default::default()
        }));
    let materials = UiDocumentNode::new(MODEL_PREVIEW_MATERIALS)
        .layout(UiLayout::column().width_full().gap(2.0).shrink(0.0));
    let material_rows = UiDocumentNode::new("editor_app_preview_material_rows")
        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0))
        .child(chrome::property_row(
            "editor_app_preview_row_albedo",
            "Albedo",
            chrome::text_field(
                format!("{PREVIEW_MATERIAL_PREFIX}albedo"),
                chrome::format_hex([0.8, 0.8, 0.8, 1.0]),
                false,
                170.0,
            ),
        ))
        .child(chrome::property_row(
            "editor_app_preview_row_metallic",
            "Metallic",
            chrome::text_field(
                format!("{PREVIEW_MATERIAL_PREFIX}metallic"),
                "0.0",
                true,
                170.0,
            ),
        ))
        .child(chrome::property_row(
            "editor_app_preview_row_roughness",
            "Roughness",
            chrome::text_field(
                format!("{PREVIEW_MATERIAL_PREFIX}roughness"),
                "0.5",
                true,
                170.0,
            ),
        ))
        .child(chrome::button(
            "editor_app_preview_material_clear",
            "Clear Override",
        ));

    UiDocumentNode::new(MODEL_PREVIEW_CONTENT)
        .layout(UiLayout::column().width_full().gap(8.0).shrink(0.0))
        .child(
            chrome::section("Asset", "editor_app_preview_asset_header").style(UiStyle::default()),
        )
        .child(summary)
        .child(chrome::section(
            "Materials",
            "editor_app_preview_materials_header",
        ))
        .child(materials)
        .child(chrome::section(
            "Selected material override",
            "editor_app_preview_material_header",
        ))
        .child(material_rows)
        .child(chrome::section(
            "Import adjustments",
            "editor_app_preview_adjust_header",
        ))
        .child(chrome::property_row(
            "editor_app_preview_row_extent",
            "Target size",
            chrome::text_field(PREVIEW_TARGET_EXTENT, "2.0", true, 120.0),
        ))
        .child(
            UiDocumentNode::new("editor_app_preview_adjust_buttons")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::button("editor_app_preview_fit", "Fit & Place"))
                .child(chrome::button(
                    "editor_app_preview_reset_transform",
                    "Reset Transform",
                )),
        )
        .child(
            UiDocumentNode::new("editor_app_preview_toggles")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .gap(10.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::checkbox(PREVIEW_WIREFRAME, false, 24.0))
                .child(
                    UiDocumentNode::new("editor_app_preview_wireframe_label")
                        .text("Wireframe debug")
                        .layout(UiLayout::default().grow().shrink(0.0)),
                )
                .child(chrome::button("editor_app_preview_isolate", "Isolate"))
                .child(chrome::button("editor_app_preview_reload", "Reload")),
        )
        .child(chrome::section(
            "Import model",
            "editor_app_preview_import_header",
        ))
        .child(
            UiDocumentNode::new("editor_app_preview_import_row")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::text_field(
                    PREVIEW_IMPORT_PATH,
                    "Models/Model.glb",
                    false,
                    220.0,
                ))
                .child(chrome::button("editor_app_preview_import", "Import")),
        )
}

/// Touch-friendly button shown while the editor overlay is hidden on mobile.
fn build_mobile_root(view_width: f32, view_height: f32) -> UiDocumentNode {
    let mut root = UiDocumentNode::new(MOBILE_ROOT)
        .layout(UiLayout::row().width_full().height_full())
        .style(UiStyle::default().visible(false))
        .child(
            UiDocumentNode::new("editor_app_mobile_bar")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height_full()
                        .padding(12.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Start),
                )
                .child(chrome::button(MOBILE_TOGGLE, "Editor")),
        );
    root.view = Some(UiView {
        size: UiSize::new(view_width.max(1.0), view_height.max(1.0)),
        order: 30,
        ..Default::default()
    });
    root
}

fn starter_scene() -> SceneEditorDocument {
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

fn starter_ui() -> UiEditorDocument {
    let mut document = UiDocument::default();
    document.roots.push(
        UiDocumentNode::new("screen")
            .layout(
                UiLayout::column()
                    .size(800.0, 600.0)
                    .padding(24.0)
                    .gap(10.0),
            )
            .style(UiStyle::default().background(UiColor::token("bg")))
            .child(
                UiDocumentNode::new("headline")
                    .layout(UiLayout::column())
                    .text("Ignit Editor"),
            )
            .child(
                UiDocumentNode::new("subtitle")
                    .layout(UiLayout::column())
                    .text("Select a document above, then edit it here."),
            ),
    );
    UiEditorDocument::new(document)
}

fn path_exists(path: &str) -> bool {
    Path::new(path).exists()
        || ignit_file_manager::FileManager::global().is_ok_and(|manager| manager.asset_exists(path))
}

// ---------------------------------------------------------------------------
// Events and input
// ---------------------------------------------------------------------------

fn handle_shortcuts(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    if state.scene_view.is_transforming() {
        return;
    }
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
            .get_resource::<UiInputCapture>()
            .is_some_and(|capture| capture.text)
    {
        run_command(world, state, EditorCommand::RemoveSelection);
    }
    let text_input = world
        .get_resource::<UiInputCapture>()
        .is_some_and(|capture| capture.text);
    if !text_input
        && !ctrl
        && (input.key_pressed(UiKey::Character('p')) || input.key_pressed(UiKey::Character('P')))
    {
        toggle_preview_isolation(world, state);
    }
    if !text_input
        && (input.key_pressed(UiKey::Character('f')) || input.key_pressed(UiKey::Character('F')))
        && state.scene_view.focus_selection(world)
    {
        state.status = "Focused selection".to_string();
    }
}

fn handle_events(world: &mut World, state: &mut EditorAppState, events: &[UiEvent]) {
    let mut selection = None;
    let mut activate: Option<usize> = None;
    let mut toolbar = Vec::new();
    let mut properties = Vec::new();
    let mut preview_properties = Vec::new();
    let mut preview_wireframe = None;
    let mut actions = Vec::new();
    for event in events {
        match event {
            UiEvent::Action { action, .. } => actions.push(action.name.clone()),
            UiEvent::Click { id, .. } => {
                let id = id.as_str();
                if let Some(index) = id.strip_prefix(TAB_PREFIX) {
                    if let Ok(index) = index.parse::<usize>() {
                        activate = Some(index);
                    }
                } else if let Some(index) = id.strip_prefix(OUTLINER_PREFIX) {
                    if let Ok(index) = index.parse::<usize>()
                        && let Some(node) = state.outliner_map.get(index)
                    {
                        selection = Some(node.clone());
                    }
                } else if id.starts_with("editor_app_") {
                    toolbar.push(id.to_string());
                }
            }
            UiEvent::ValueChanged { id, value, .. } | UiEvent::Submit { id, value, .. } => {
                if let Some(property) = id.as_str().strip_prefix(INSPECTOR_PREFIX) {
                    properties.push((property.to_string(), value.clone()));
                } else if let Some(property) = id.as_str().strip_prefix(PREVIEW_MATERIAL_PREFIX) {
                    preview_properties.push((property.to_string(), value.clone()));
                } else if id.as_str() == PREVIEW_WIREFRAME {
                    preview_wireframe = value.parse::<bool>().ok();
                } else if id.as_str() == PREVIEW_IMPORT_PATH {
                    state.preview_import_path = value.clone();
                    if matches!(event, UiEvent::Submit { .. }) {
                        actions.push("preview.import".to_string());
                    }
                } else if id.as_str() == PREVIEW_TARGET_EXTENT {
                    state.preview_target_extent = value.clone();
                    if matches!(event, UiEvent::Submit { .. }) {
                        actions.push("preview.fit".to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(index) = activate {
        let document = world
            .get_resource::<EditorShell>()
            .and_then(|shell| shell.document_ids().get(index).copied());
        if let Some(document) = document
            && let Some(mut shell) = world.get_resource_mut::<EditorShell>()
        {
            shell.commit_pending("Edit");
            if shell.activate(document) {
                state.status = format!(
                    "Switched to {}",
                    shell
                        .active_document()
                        .map(|document| document.title())
                        .unwrap_or_default()
                );
                state.inspector_signature.clear();
            }
        }
    }
    if let Some(node) = selection {
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Select");
            shell.select_one(node.clone());
            state.status = format!("Selected {node}");
        }
        if state.scene_view.isolated().is_some() {
            state.scene_view.set_isolated(Some(node.clone()));
        }
        state.preview_selected_material = 0;
        state.preview_fields_key.clear();
        state.inspector_signature.clear();
    }
    for (property, raw) in properties {
        let Some(kind) = state.inspector_kinds.get(&property).cloned() else {
            continue;
        };
        match chrome::parse_property(&kind, &raw) {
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
    for (property, raw) in preview_properties {
        apply_preview_material_property(world, state, &property, &raw);
    }
    if let Some(on) = preview_wireframe {
        set_debug_wireframe(world, on);
        state.status = if on {
            "Model wireframe overlay on".to_string()
        } else {
            "Model wireframe overlay off".to_string()
        };
    }
    for id in toolbar {
        handle_toolbar(world, state, &id);
    }
    for action in actions {
        handle_menu_action(world, state, &action);
    }
}

fn handle_menu_action(world: &mut World, state: &mut EditorAppState, action: &str) {
    match action {
        "editor.save" => save_document(world, state),
        "editor.save_all" => save_all(world, state),
        "editor.reload" => reload_active(world, state),
        "editor.close" => close_active(world, state),
        "editor.exit" => {
            if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
                events.push(EngineEvent::RequestClose);
            }
        }
        "editor.undo" => undo(world, state),
        "editor.redo" => redo(world, state),
        "editor.add" => run_command(world, state, EditorCommand::AddItem),
        "editor.delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "editor.duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "editor.focus" => {
            if state.scene_view.focus_selection(world) {
                state.status = "Focused selection".to_string();
            }
        }
        "scene.tool.move" => set_scene_tool(state, SceneTransformTool::Move),
        "scene.tool.rotate" => set_scene_tool(state, SceneTransformTool::Rotate),
        "scene.tool.scale" => set_scene_tool(state, SceneTransformTool::Scale),
        "scene.isolate" | "preview.isolate" => toggle_preview_isolation(world, state),
        "view.viewport" => toggle_viewport(world, state),
        "view.viewport_float" => toggle_floating_viewport(world, state),
        "view.reset_layout" => reset_layout(world, state),
        "view.outliner" | "view.inspector" => focus_dock_window(world, OUTLINER),
        "view.model_preview" => show_model_preview(world, state),
        "preview.fit" => fit_selected_model(world, state),
        "preview.reset_transform" => reset_selected_model_transform(world, state),
        "preview.reload" => reload_model_preview(state),
        "preview.import" => import_model_from_preview(world, state),
        "preview.clear_material" => clear_preview_material(world, state),
        "view.fly" => {
            if matches!(active_center(world), CenterDocument::Scene { .. }) {
                state.scene_view.toggle_camera_mode(world);
                state.status = camera_mode_status(&state.scene_view);
            }
        }
        "view.performance" => toggle_debug_panel(world, state, 0),
        "view.console" => toggle_debug_panel(world, state, 1),
        "view.rendering" => toggle_debug_panel(world, state, 2),
        "view.animation" => toggle_debug_panel(world, state, 3),
        "view.pipeline" => toggle_debug_panel(world, state, 4),
        "view.audio" => toggle_debug_panel(world, state, 5),
        "editor.help.shortcuts" => open_help(world, state, HELP_SHORTCUTS),
        "editor.help.about" => open_help(world, state, HELP_ABOUT),
        _ => {}
    }
}

fn toggle_viewport(world: &mut World, state: &mut EditorAppState) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    dock.toggle_viewport();
    let open = dock.viewport_open();
    let floating = dock.viewport_floating();
    drop(dock);
    state.status = match (open, floating) {
        (false, _) => "Closed Viewport".to_string(),
        (true, true) => "Floating Viewport".to_string(),
        (true, false) => "Opened Viewport".to_string(),
    };
}

fn toggle_floating_viewport(world: &mut World, state: &mut EditorAppState) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let rect = dock
        .viewport
        .rect()
        .unwrap_or(UiRect::new(80.0, 80.0, 720.0, 480.0));
    dock.toggle_floating_viewport(rect);
    let floating = dock.viewport_floating();
    drop(dock);
    state.status = if floating {
        "Floating Viewport".to_string()
    } else {
        "Docked Viewport".to_string()
    };
}

fn reset_layout(world: &mut World, state: &mut EditorAppState) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    dock.set_layout(default_layout());
    drop(dock);
    close_orphaned_windows(world, state.debug_docked);
    if state.debug_docked {
        sync_docked_panel_flags(world);
    }
    state.status = "Reset layout".to_string();
}

fn focus_dock_window(world: &mut World, window: &str) {
    let Some(mut dock) = world.get_resource_mut::<UiDockState>() else {
        return;
    };
    let mut layout = dock.layout.clone();
    let id = UiId::from(window);
    if layout.contains(&id) {
        if layout.focus_window(&id) {
            dock.set_layout(layout);
        }
        return;
    }
    if layout.dock_root(id, UiDockSide::Left).is_ok() {
        dock.set_layout(layout);
    }
}

fn open_help(world: &mut World, state: &mut EditorAppState, id: &str) {
    let shown = set_modal_visible(world, id, true);
    if shown {
        state.status = match id {
            HELP_SHORTCUTS => "Shortcuts".to_string(),
            HELP_ABOUT => "About Ignit Editor".to_string(),
            _ => state.status.clone(),
        };
    }
}

fn set_modal_visible(world: &mut World, id: &str, open: bool) -> bool {
    let Some(entity) = ui_entity(world, id) else {
        return false;
    };
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
        && let ignit_ui::UiWidgetSpec::Modal { open: current } = &mut widget.spec
    {
        *current = open;
    }
    if let Some(store) = world.get_component_store_mut::<UiStyle>()
        && let Some(style) = store.get_mut_store().get_component_mut(entity.index)
    {
        style.visible = Some(open);
    }
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | UiDirty::LAYOUT
            | UiDirty::PAINT;
        store.attach(entity.index, next);
    }
    true
}

fn reload_active(world: &mut World, state: &mut EditorAppState) {
    let Some((id, path, kind)) = world.get_resource::<EditorShell>().and_then(|shell| {
        let id = shell.active_id()?;
        let path = shell.document_path(id)?.to_string();
        let kind = shell.document(id)?.kind().to_string();
        Some((id, path, kind))
    }) else {
        state.status = "No document path to reload".to_string();
        return;
    };
    let loaded: Result<Box<dyn EditorDocument>, String> = match kind.as_str() {
        "scene" => SceneEditorDocument::load(&path)
            .map(|document| Box::new(document) as Box<dyn EditorDocument>),
        "ui" => UiEditorDocument::load(&path)
            .map(|document| Box::new(document) as Box<dyn EditorDocument>),
        _ => Err(format!("unknown document kind '{kind}'")),
    };
    match loaded {
        Ok(document) => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.replace_document(id, document);
            }
            state.inspector_signature.clear();
            state.status = format!("Reloaded {path}");
        }
        Err(error) => {
            state.status = error.clone();
            notify(
                world,
                UiNotificationSeverity::Warning,
                "Reload failed",
                error,
                "editor-reload",
            );
        }
    }
}

fn close_active(world: &mut World, state: &mut EditorAppState) {
    let Some(id) = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_id())
    else {
        return;
    };
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>()
        && shell.close_document(id)
    {
        state.status = "Closed document".to_string();
        state.inspector_signature.clear();
    }
}

fn handle_toolbar(world: &mut World, state: &mut EditorAppState, id: &str) {
    if let Some(index) = id.strip_prefix("editor_app_preview_slot_")
        && let Ok(index) = index.parse::<usize>()
    {
        state.preview_selected_material = index;
        state.preview_fields_key.clear();
        return;
    }
    match id {
        "editor_app_save" => save_document(world, state),
        "editor_app_save_all" => save_all(world, state),
        "editor_app_undo" => undo(world, state),
        "editor_app_redo" => redo(world, state),
        "editor_app_add" => run_command(world, state, EditorCommand::AddItem),
        "editor_app_delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "editor_app_duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "editor_app_debug" => toggle_debug_panels(world, state),
        "editor_app_tool_move" => set_scene_tool(state, SceneTransformTool::Move),
        "editor_app_tool_rotate" => set_scene_tool(state, SceneTransformTool::Rotate),
        "editor_app_tool_scale" => set_scene_tool(state, SceneTransformTool::Scale),
        "editor_app_open_model_preview" => show_model_preview(world, state),
        "editor_app_preview_fit" => fit_selected_model(world, state),
        "editor_app_preview_reset_transform" => reset_selected_model_transform(world, state),
        "editor_app_preview_reload" => reload_model_preview(state),
        "editor_app_preview_import" => import_model_from_preview(world, state),
        "editor_app_preview_isolate" => toggle_preview_isolation(world, state),
        "editor_app_preview_material_clear" => clear_preview_material(world, state),
        "editor_app_help_shortcuts_close" => {
            set_modal_visible(world, HELP_SHORTCUTS, false);
        }
        "editor_app_help_about_close" => {
            set_modal_visible(world, HELP_ABOUT, false);
        }
        _ => {}
    }
}

fn run_command(world: &mut World, state: &mut EditorAppState, command: EditorCommand) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.run_command(command))
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(()) => format!("{command:?}"),
        Err(error) => error,
    };
}

fn toggle_debug_panels(world: &mut World, state: &mut EditorAppState) {
    if state.debug_docked {
        show_debug_panel(world, state, 0);
        return;
    }
    let next = {
        let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>()
        else {
            state.status = "Debug UI is not installed".to_string();
            return;
        };
        let next = !debug.next_visible;
        debug.next_visible = next;
        debug.visible = next;
        next
    };
    state.status = if next {
        "Debug panels shown".to_string()
    } else {
        "Debug panels hidden".to_string()
    };
    set_debug_layer(world, next);
}

fn save_document(world: &mut World, state: &mut EditorAppState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.save_active())
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(_) => "Saved".to_string(),
        Err(error) => {
            notify(
                world,
                UiNotificationSeverity::Critical,
                "Save failed",
                error.clone(),
                "editor-save",
            );
            error
        }
    };
}

fn save_all(world: &mut World, state: &mut EditorAppState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.save_all())
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(count) => format!("Saved {count} document(s)"),
        Err(error) => {
            notify(
                world,
                UiNotificationSeverity::Critical,
                "Save all failed",
                error.clone(),
                "editor-save",
            );
            error
        }
    };
}

fn undo(world: &mut World, state: &mut EditorAppState) {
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

fn redo(world: &mut World, state: &mut EditorAppState) {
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
// Centre viewport
// ---------------------------------------------------------------------------

enum CenterDocument {
    None,
    Scene { revision: u64 },
    Ui { revision: u64 },
}

fn active_center(world: &World) -> CenterDocument {
    let Some(shell) = world.get_resource::<EditorShell>() else {
        return CenterDocument::None;
    };
    let Some(document) = shell.active_document() else {
        return CenterDocument::None;
    };
    if let Some(scene) = document.as_any().downcast_ref::<SceneEditorDocument>() {
        return CenterDocument::Scene {
            revision: scene.state_revision(),
        };
    }
    if let Some(ui) = document.as_any().downcast_ref::<UiEditorDocument>() {
        return CenterDocument::Ui {
            revision: ui.state_revision(),
        };
    }
    CenterDocument::None
}

fn active_scene(world: &World) -> Option<SceneBuilder> {
    world
        .get_resource::<EditorShell>()?
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()
        .map(|scene| scene.scene().clone())
}

fn active_ui(world: &World) -> Option<UiDocument> {
    world
        .get_resource::<EditorShell>()?
        .active_document()?
        .as_any()
        .downcast_ref::<UiEditorDocument>()
        .map(|ui| ui.document().clone())
}

fn sync_center(world: &mut World, state: &mut EditorAppState) {
    match active_center(world) {
        CenterDocument::Scene { revision } => {
            set_floating_scene_visible(world, true);
            clear_ui_preview(world, state);
            if state.scene_view.revision() != revision
                && let Some(scene) = active_scene(world)
            {
                state.scene_view.sync(world, &scene, revision);
            }
            state.scene_view.update_camera(world);
            state.scene_view.update_marker(world, SELECTION_MARKER);
        }
        CenterDocument::Ui { revision } => {
            set_floating_scene_visible(world, false);
            state.scene_view.hide_content(world);
            state.scene_view.hide_transform_gizmo(world);
            hide_marker(world);
            if revision != state.ui_revision
                && state.ui_drag.is_none()
                && let Some(document) = active_ui(world)
            {
                sync_ui_preview(world, state, &document, revision);
            } else {
                apply_ui_views(world, state);
            }
        }
        CenterDocument::None => {
            set_floating_scene_visible(world, false);
            clear_ui_preview(world, state);
            state.scene_view.clear(world);
            state.scene_view.hide_transform_gizmo(world);
            hide_marker(world);
        }
    }
}

/// Shows or hides the offscreen scene image inside the floating viewport.
///
/// The floating window is also the UI-document centre, where the preview root
/// paints over it; hiding the scene image avoids a stale 3D frame behind the
/// preview.
fn set_floating_scene_visible(world: &mut World, visible: bool) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(FLOATING_VIEWPORT_BODY)) {
        let current = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(handle.entity.index)
                .and_then(|style| style.visible)
        });
        if current != Some(visible) {
            handle.set_visible(world, visible);
        }
    }
}

fn sync_ui_preview(
    world: &mut World,
    state: &mut EditorAppState,
    document: &UiDocument,
    revision: u64,
) {
    clear_ui_preview(world, state);
    match ignit_ui::spawn_document(world, document, Some(UI_PREVIEW)) {
        Ok(roots) => {
            state.ui_roots = roots;
            state.ui_revision = revision;
        }
        Err(error) => state.status = format!("Preview failed: {error}"),
    }
    apply_ui_views(world, state);
}

fn apply_ui_views(world: &mut World, state: &EditorAppState) {
    if state.ui_roots.is_empty() {
        return;
    }
    let Some(viewport) = viewport_rect(world) else {
        for root in &state.ui_roots {
            if let Some(store) = world.get_component_store_mut::<UiView>()
                && let Some(current) = store.get_mut_store().get_component_mut(root.index)
            {
                current.visible = false;
            }
        }
        return;
    };
    let preview = world
        .get_resource::<EditorShell>()
        .map(|shell| *shell.preview())
        .unwrap_or_default();
    let mut view = canvas::preview_view(viewport, &preview);
    view.visible = true;
    for root in &state.ui_roots {
        if let Some(store) = world.get_component_store_mut::<UiView>()
            && let Some(current) = store.get_mut_store().get_component_mut(root.index)
        {
            *current = view;
        }
    }
}

fn clear_ui_preview(world: &mut World, state: &mut EditorAppState) {
    if state.ui_roots.is_empty() && state.ui_revision == u64::MAX {
        return;
    }
    ignit_ui::despawn_document(world, UI_PREVIEW);
    state.ui_roots.clear();
    state.ui_revision = u64::MAX;
}

fn viewport_rect(world: &World) -> Option<UiRect> {
    let hidden = world.get_resource::<UiDockState>().is_some_and(|dock| {
        if !dock.enabled {
            return false;
        }
        match dock.layout.viewport_mode {
            ignit_ui::UiViewportMode::Docked => !dock.layout.viewport_active(),
            ignit_ui::UiViewportMode::Floating { .. } => false,
            ignit_ui::UiViewportMode::Closed => true,
        }
    });
    if hidden {
        return None;
    }
    let docking = world
        .get_resource::<UiDockState>()
        .is_some_and(|dock| dock.enabled);
    let rect = world
        .get_resource::<UiViewportRect>()
        .map(|viewport| *viewport)
        .and_then(|viewport| viewport.rect());
    if rect.is_none() && docking {
        return None;
    }
    rect.or(Some(UiRect::new(0.0, 0.0, 1440.0, 900.0)))
}

fn handle_viewport(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    match active_center(world) {
        CenterDocument::Scene { .. } => {
            let mode = state.scene_view.mode;
            if let Some(pick) = state.scene_view.handle_input(world, input) {
                state.inspector_signature.clear();
                state.preview_selected_material = 0;
                state.preview_fields_key.clear();
                state.status = match pick {
                    ViewportPick::Entity(id) => {
                        if state.scene_view.isolated().is_some() {
                            state.scene_view.set_isolated(Some(id.clone()));
                        }
                        format!("Selected {id}")
                    }
                    ViewportPick::Empty => "Cleared selection".to_string(),
                };
            }
            if state.scene_view.mode != mode {
                state.status = camera_mode_status(&state.scene_view);
            }
        }
        CenterDocument::Ui { .. } => handle_ui_input(world, state, input),
        CenterDocument::None => {}
    }
}

/// Status line describing the active viewport camera mode.
fn camera_mode_status(view: &SceneViewport) -> String {
    if view.is_flying() {
        "Free-flight camera · WASD/QE move · Shift boost · G or Esc to orbit".to_string()
    } else {
        "Orbit camera · G for free-flight".to_string()
    }
}

fn handle_ui_input(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    let Some(viewport) = viewport_rect(world) else {
        state.ui_pan = None;
        state.ui_drag = None;
        return;
    };
    if !viewport.contains(input.pointer) {
        if input.primary_released {
            state.ui_pan = None;
            state.ui_drag = None;
        }
        return;
    }
    if ignit_ui::window_at(world, input.pointer).is_some() {
        if input.primary_released {
            state.ui_pan = None;
            state.ui_drag = None;
        }
        return;
    }
    let preview = world
        .get_resource::<EditorShell>()
        .map(|shell| *shell.preview())
        .unwrap_or_default();
    let zoom = preview.zoom.max(0.05);
    if input.wheel.y.abs() > 0.01 {
        // Positive wheel is scroll-down; scrolling down zooms out.
        let factor = if input.wheel.y > 0.0 { 1.0 / 1.1 } else { 1.1 };
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.preview_mut().set_zoom(preview.zoom * factor);
        }
        return;
    }
    let logical = UiPoint::new(input.pointer.x / zoom, input.pointer.y / zoom);
    if input.primary_pressed && input.modifiers.alt {
        state.ui_pan = Some(input.pointer);
        return;
    }
    if input.primary_pressed && !input.modifiers.alt {
        let (hit, drag) = {
            let Some(shell) = world.get_resource::<EditorShell>() else {
                return;
            };
            let Some(document) = shell
                .active_document()
                .and_then(|document| document.as_any().downcast_ref::<UiEditorDocument>())
            else {
                return;
            };
            let hit = canvas::hit_test_document(world, document.document(), logical);
            let drag = hit
                .as_deref()
                .and_then(|id| canvas::start_drag(world, document, id, input.pointer, zoom));
            (hit, drag)
        };
        if let Some(id) = &hit {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.select_one(id.clone());
            }
            state.status = format!("Selected {id}");
        } else if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.select(Selection::none());
        }
        state.ui_drag = drag;
    }
    if let Some(origin) = state.ui_pan
        && input.primary_down
    {
        let delta = UiPoint::new(input.pointer.x - origin.x, input.pointer.y - origin.y);
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.preview_mut().pan_by(delta.x, delta.y);
        }
        state.ui_pan = Some(input.pointer);
    }
    if let Some(drag) = state.ui_drag.clone()
        && input.primary_down
    {
        let (id, updates) = match &drag {
            CanvasDrag::Move { id, .. } | CanvasDrag::Resize { id, .. } => {
                (id.clone(), drag.updates(input.pointer, zoom))
            }
        };
        for (property, value) in updates {
            canvas::apply_preview_layout_property(world, &id, property, &value);
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                let _ = shell.set_property_live(property, value);
            }
        }
    }
    if input.primary_released {
        state.ui_pan = None;
        state.ui_drag = None;
    }
}

fn hide_marker(world: &mut World) {
    let Some(handle) = UiHandle::find(world, &UiId::from(SELECTION_MARKER)) else {
        return;
    };
    handle.set_visible(world, false);
}

// ---------------------------------------------------------------------------
// Model preview and material editing
// ---------------------------------------------------------------------------

fn selected_model_snapshot(world: &World) -> Option<ignit_procgeo::scene::SceneModel> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    document.selected_model_entry().cloned()
}

fn edit_scene_document(
    world: &mut World,
    label: &str,
    edit: impl FnOnce(&mut SceneEditorDocument) -> Result<(), String>,
) -> Result<(), String> {
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return Err("editor shell missing".to_string());
    };
    shell.edit(label, |document| {
        let scene = document
            .as_any_mut()
            .downcast_mut::<SceneEditorDocument>()
            .ok_or_else(|| "active document is not a scene".to_string())?;
        edit(scene)
    })
}

fn sync_model_preview(world: &mut World, state: &mut EditorAppState) {
    let model = selected_model_snapshot(world);
    let path = model.as_ref().map(|model| model.path.clone());
    if state.preview_path != path {
        state.preview_path = path.clone();
        state.preview_selected_material = 0;
        state.preview_fields_key.clear();
        state.preview_materials_signature.clear();
        state.preview_summary_signature.clear();
        state.preview_data = None;
        state.preview_error = None;
        if let Some(path) = path {
            if path.trim().is_empty() {
                state.preview_error = Some("model path is empty".to_string());
            } else {
                match inspect_model(path) {
                    Ok(data) => state.preview_data = Some(data),
                    Err(error) => state.preview_error = Some(error),
                }
            }
        }
    }

    let wireframe = world
        .get_resource::<DebugToggleState>()
        .map(|toggle| toggle.settings.wireframe)
        .unwrap_or(false);
    set_checkbox(world, PREVIEW_WIREFRAME, wireframe);

    let Some(model) = model else {
        update_preview_summary(
            world,
            state,
            "Select a glTF model to inspect its asset and materials.",
        );
        if !state.preview_materials_signature.is_empty() {
            state.preview_materials_signature.clear();
            if let Some(list) = ui_entity(world, MODEL_PREVIEW_MATERIALS) {
                clear_children(world, list);
            }
        }
        if !state.preview_fields_key.is_empty() {
            state.preview_fields_key.clear();
            write_preview_material_fields(world, [0.8, 0.8, 0.8, 1.0], 0.0, 0.5);
        }
        return;
    };

    let summary = if let Some(error) = &state.preview_error {
        format!("Asset: {}\nError: {error}", model.path)
    } else if let Some(data) = &state.preview_data {
        let size = data.size();
        let transform = &model.transform;
        let warnings = if data.errors.is_empty() {
            String::new()
        } else {
            format!("\nImport warnings: {}", data.errors.join("; "))
        };
        format!(
            "Asset: {}\nParts: {} · Vertices: {}\nTriangles: {} · Materials: {}\nSize: {:.3} × {:.3} × {:.3}\nBounds: [{:.2}, {:.2}, {:.2}] → [{:.2}, {:.2}, {:.2}]\nPlacement: pos [{:.2}, {:.2}, {:.2}] · scale [{:.2}, {:.2}, {:.2}]\nOverrides: {}{}",
            model.path,
            data.parts.len(),
            data.vertex_count,
            data.triangle_count,
            data.materials.len(),
            size[0],
            size[1],
            size[2],
            data.bounds_min[0],
            data.bounds_min[1],
            data.bounds_min[2],
            data.bounds_max[0],
            data.bounds_max[1],
            data.bounds_max[2],
            transform.position[0],
            transform.position[1],
            transform.position[2],
            transform.scale[0],
            transform.scale[1],
            transform.scale[2],
            model.material_overrides.len(),
            warnings,
        )
    } else {
        format!("Asset: {}\nLoading preview…", model.path)
    };
    update_preview_summary(world, state, &summary);

    let data = state.preview_data.clone();
    let material_signature = format!(
        "{}|{}|{}|{:?}",
        model.id.clone().unwrap_or_default(),
        model.path,
        state.preview_selected_material,
        model.material_overrides
    );
    if state.preview_materials_signature != material_signature {
        state.preview_materials_signature = material_signature;
        if let Some(list) = ui_entity(world, MODEL_PREVIEW_MATERIALS) {
            clear_children(world, list);
            if let Some(data) = &data {
                if data.materials.is_empty() {
                    let empty = UiDocumentNode::new("editor_app_preview_no_materials")
                        .text("No materials reported")
                        .layout(UiLayout::column().width_full().shrink(0.0))
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 12.0,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        }));
                    ignit_ui::spawn_subtree(world, &empty, list);
                }
                for (index, material) in data.materials.iter().enumerate() {
                    let selected = index == state.preview_selected_material;
                    let edited = model.material_overrides.iter().any(|entry| {
                        entry.part == material.part as u32 && entry.slot == material.slot as u32
                    });
                    let name = material.name.as_deref().unwrap_or("Unnamed material");
                    let label = format!(
                        "{}P{}:{} {name}{}",
                        if selected { "▸ " } else { "" },
                        material.part,
                        material.slot,
                        if edited { " [override]" } else { "" },
                    );
                    let row = chrome::button(format!("editor_app_preview_slot_{index}"), label);
                    ignit_ui::spawn_subtree(world, &row, list);
                }
            }
        }
    }

    let selected_material = data
        .as_ref()
        .and_then(|data| data.materials.get(state.preview_selected_material))
        .cloned();
    let fields_key = match &selected_material {
        Some(entry) => format!(
            "{}|{}|{}|{}",
            model.id.clone().unwrap_or_default(),
            model.path,
            entry.part,
            entry.slot
        ),
        None => format!("{}|none", model.path),
    };
    if state.preview_fields_key != fields_key {
        state.preview_fields_key = fields_key;
        let material = selected_material.as_ref().and_then(|entry| {
            model
                .material_overrides
                .iter()
                .find(|override_entry| {
                    override_entry.part == entry.part as u32
                        && override_entry.slot == entry.slot as u32
                })
                .map(|override_entry| override_entry.material.clone())
        });
        let (albedo, metallic, roughness) = match material {
            Some(SceneMaterial::Color {
                albedo,
                metallic,
                roughness,
            }) => (albedo, metallic, roughness),
            _ => ([0.8, 0.8, 0.8, 1.0], 0.0, 0.5),
        };
        write_preview_material_fields(world, albedo, metallic, roughness);
    }
}

fn write_preview_material_fields(
    world: &mut World,
    albedo: [f32; 4],
    metallic: f32,
    roughness: f32,
) {
    set_text_field_value(
        world,
        &format!("{PREVIEW_MATERIAL_PREFIX}albedo"),
        &chrome::format_hex(albedo),
    );
    set_text_field_value(
        world,
        &format!("{PREVIEW_MATERIAL_PREFIX}metallic"),
        &chrome::format_number(metallic as f64),
    );
    set_text_field_value(
        world,
        &format!("{PREVIEW_MATERIAL_PREFIX}roughness"),
        &chrome::format_number(roughness as f64),
    );
}

fn update_preview_summary(world: &mut World, state: &mut EditorAppState, summary: &str) {
    if state.preview_summary_signature == summary {
        return;
    }
    state.preview_summary_signature = summary.to_string();
    set_label(world, MODEL_PREVIEW_SUMMARY, summary);
}

fn set_text_field_value(world: &mut World, id: &str, value: &str) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let mut widget_changed = false;
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>() {
        let store = store.get_mut_store();
        if let Some(widget) = store.get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::TextBox { value: current, .. } = &mut widget.spec
            && current != value
        {
            *current = value.to_string();
            widget.cursor = value.len();
            widget.anchor = value.len();
            widget.scroll_x = 0.0;
            widget_changed = true;
        }
    }
    let text_changed = world
        .get_component_store::<UiText>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|text| text.value.clone())
        })
        .is_none_or(|current| current != value);
    if text_changed {
        let _ = world.attach_component(&entity, ignit_ui::UiText::new(value));
    }
    if widget_changed || text_changed {
        mark_ui_dirty(
            world,
            entity,
            UiDirty::TEXT | UiDirty::LAYOUT | UiDirty::PAINT,
        );
    }
}

fn set_checkbox(world: &mut World, id: &str, checked: bool) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>() {
        let store = store.get_mut_store();
        if let Some(widget) = store.get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::Checkbox { checked: current } = &mut widget.spec
            && *current != checked
        {
            *current = checked;
            changed = true;
        }
    }
    if changed {
        mark_ui_dirty(world, entity, UiDirty::PAINT);
    }
}

fn mark_ui_dirty(world: &mut World, entity: Entity, bits: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(dirty) = store.get_mut_store().get_component_mut(entity.index)
    {
        *dirty |= bits;
    }
}

fn set_debug_wireframe(world: &mut World, on: bool) {
    if let Some(mut toggle) = world.get_resource_mut::<DebugToggleState>() {
        toggle.settings.wireframe = on;
    }
    if let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>() {
        debug.dirty = true;
    }
}

fn set_scene_tool(state: &mut EditorAppState, tool: SceneTransformTool) {
    state.scene_view.tool = tool;
    state.status = format!("{} tool", tool.label());
}

fn toggle_preview_isolation(world: &mut World, state: &mut EditorAppState) {
    let isolated = state.scene_view.toggle_isolated_selection(world);
    if let Some(id) = isolated {
        let _ = state.scene_view.focus_selection(world);
        state.status = format!("Isolating {id}");
    } else if state.scene_view.isolated().is_none() {
        state.status = "Isolation cleared".to_string();
    }
}

fn show_model_preview(world: &mut World, state: &mut EditorAppState) {
    focus_dock_window(world, MODEL_PREVIEW);
    state.status = "Model Preview".to_string();
}

fn reload_model_preview(state: &mut EditorAppState) {
    state.preview_path = None;
    state.preview_error = None;
    state.preview_data = None;
    state.preview_summary_signature.clear();
    state.preview_materials_signature.clear();
    state.preview_fields_key.clear();
    state.status = "Reloaded model preview".to_string();
}

fn fit_selected_model(world: &mut World, state: &mut EditorAppState) {
    let Some(data) = state.preview_data.clone() else {
        state.status = "Select a model with a loaded preview first".to_string();
        return;
    };
    let target = state
        .preview_target_extent
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| *value > 0.0)
        .unwrap_or(2.0);
    let transform = data.suggested_transform(target);
    match edit_scene_document(world, "Fit model to preview", |document| {
        document.set_selected_model_transform(transform)
    }) {
        Ok(()) => state.status = format!("Fitted model to {target} units"),
        Err(error) => state.status = error,
    }
}

fn reset_selected_model_transform(world: &mut World, state: &mut EditorAppState) {
    match edit_scene_document(world, "Reset model transform", |document| {
        document.set_selected_model_transform(TransformDef::default())
    }) {
        Ok(()) => state.status = "Reset model transform".to_string(),
        Err(error) => state.status = error,
    }
}

fn import_model_from_preview(world: &mut World, state: &mut EditorAppState) {
    let path = state.preview_import_path.trim().to_string();
    if path.is_empty() {
        state.status = "Model path cannot be empty".to_string();
        return;
    }
    match edit_scene_document(world, "Import model", |document| {
        document.add_model_from_path(&path).map(|_| ())
    }) {
        Ok(()) => {
            state.preview_path = None;
            state.status = format!("Imported {path}");
        }
        Err(error) => state.status = error,
    }
}

fn preview_material_kind(property: &str) -> Option<PropertyKind> {
    match property {
        "albedo" => Some(PropertyKind::Color),
        "metallic" | "roughness" => Some(PropertyKind::bounded_number(0.0, 1.0, 0.05)),
        _ => None,
    }
}

fn apply_preview_material_property(
    world: &mut World,
    state: &mut EditorAppState,
    property: &str,
    raw: &str,
) {
    let Some(kind) = preview_material_kind(property) else {
        return;
    };
    let value = match chrome::parse_property(&kind, raw) {
        Ok(value) => value,
        Err(error) => {
            state.status = error;
            return;
        }
    };
    let Some(entry) = state
        .preview_data
        .as_ref()
        .and_then(|data| data.materials.get(state.preview_selected_material))
        .cloned()
    else {
        state.status = "Select a model material first".to_string();
        return;
    };
    let existing = selected_model_snapshot(world).and_then(|model| {
        model
            .material_overrides
            .into_iter()
            .find(|override_entry| {
                override_entry.part == entry.part as u32 && override_entry.slot == entry.slot as u32
            })
            .map(|override_entry| override_entry.material)
    });
    let mut material = match existing {
        Some(material @ SceneMaterial::Color { .. }) => material,
        _ => SceneMaterial::Color {
            albedo: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
        },
    };
    if let SceneMaterial::Color {
        albedo,
        metallic,
        roughness,
    } = &mut material
    {
        match property {
            "albedo" => {
                if let Some(color) = value.color() {
                    *albedo = color;
                }
            }
            "metallic" => {
                if let Some(number) = value.number() {
                    *metallic = number.clamp(0.0, 1.0) as f32;
                }
            }
            "roughness" => {
                if let Some(number) = value.number() {
                    *roughness = number.clamp(0.0, 1.0) as f32;
                }
            }
            _ => {}
        }
    }
    let part = entry.part as u32;
    let slot = entry.slot as u32;
    match edit_scene_document(world, "Edit model material", |document| {
        document.set_selected_model_material_override(part, slot, Some(material))
    }) {
        Ok(()) => state.status = format!("Set model material {property}"),
        Err(error) => state.status = error,
    }
}

fn clear_preview_material(world: &mut World, state: &mut EditorAppState) {
    let Some(entry) = state
        .preview_data
        .as_ref()
        .and_then(|data| data.materials.get(state.preview_selected_material))
        .cloned()
    else {
        state.status = "Select a model material first".to_string();
        return;
    };
    let part = entry.part as u32;
    let slot = entry.slot as u32;
    match edit_scene_document(world, "Clear model material override", |document| {
        document.set_selected_model_material_override(part, slot, None)
    }) {
        Ok(()) => {
            state.preview_fields_key.clear();
            state.status = "Cleared model material override".to_string();
        }
        Err(error) => state.status = error,
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn rebuild_outliner(world: &mut World, state: &mut EditorAppState) {
    let (active, revision, selection, rows) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        (
            shell.active_id(),
            shell
                .active_document()
                .map(|document| document.state_revision())
                .unwrap_or(0),
            shell.selection().primary().map(str::to_string),
            shell.outliner(),
        )
    };
    if active == state.outliner_document
        && revision == state.outliner_revision
        && selection == state.outliner_selection
    {
        return;
    }
    state.outliner_document = active;
    state.outliner_revision = revision;
    state.outliner_selection = selection.clone();
    state.outliner_map = rows.iter().map(|row| row.id.clone()).collect();
    let Some(list) = ui_entity(world, OUTLINER_LIST) else {
        return;
    };
    clear_children(world, list);
    for (index, row) in rows.iter().enumerate() {
        let node = chrome::outliner_row(
            format!("{OUTLINER_PREFIX}{index}"),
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

fn rebuild_inspector(world: &mut World, state: &mut EditorAppState) {
    let (active, selection, properties) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        (shell.active_id(), shell.selection(), shell.properties())
    };
    let signature = format!(
        "{}|{}|{}",
        active.map(|id| id.0).unwrap_or(0),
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
                format!("editor_app_inspector_group_{}", chrome::widget_safe(&group)),
            );
            ignit_ui::spawn_subtree(world, &header, list);
        }
        state
            .inspector_kinds
            .insert(property.id.clone(), property.kind.clone());
        let input = inspector_input(&property);
        let row = chrome::property_row(
            format!(
                "editor_app_inspector_row_{}",
                chrome::widget_safe(&property.id)
            ),
            property.label.clone(),
            input,
        );
        ignit_ui::spawn_subtree(world, &row, list);
    }
}

fn inspector_input(property: &PropertyDescriptor) -> UiDocumentNode {
    let id = format!("{INSPECTOR_PREFIX}{}", property.id);
    match &property.kind {
        PropertyKind::Text => {
            chrome::text_field(id, property.value.text().unwrap_or_default(), false, 190.0)
        }
        PropertyKind::Bool => chrome::checkbox(id, property.value.bool().unwrap_or(false), 24.0),
        PropertyKind::Number { .. } | PropertyKind::Integer { .. } => chrome::text_field(
            id,
            chrome::format_number(property.value.number().unwrap_or(0.0)),
            true,
            190.0,
        ),
        PropertyKind::Color => {
            let color = property.value.color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
            chrome::text_field(id, chrome::format_hex(color), false, 130.0)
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

fn update_tabs(world: &mut World, state: &mut EditorAppState) {
    let (documents, active) = world
        .get_resource::<EditorShell>()
        .map(|shell| (shell.documents(), shell.active_id()))
        .unwrap_or_default();
    let signature = documents
        .iter()
        .map(|document| {
            format!(
                "{}:{}:{}:{}",
                document.id.0,
                document.title,
                document.dirty,
                active == Some(document.id)
            )
        })
        .collect::<Vec<_>>()
        .join("|");
    if signature == state.tabs_signature {
        return;
    }
    state.tabs_signature = signature;
    for (index, document) in documents.iter().enumerate().take(2) {
        let marker = if active == Some(document.id) {
            "▸ "
        } else {
            ""
        };
        let dirty = if document.dirty { " ●" } else { "" };
        set_label(
            world,
            &format!("{TAB_PREFIX}{index}_label"),
            &format!("{marker}{}{dirty}", document.title),
        );
    }
}

fn update_toolbar(world: &mut World, state: &EditorAppState) {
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
        "{} {} · tool: {} · undo: {} · redo: {} · {}",
        title,
        if dirty { "●" } else { "" },
        state.scene_view.tool.label(),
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

/// Shows or hides the editor overlay and restores the game camera when hidden.
fn set_editor_visible(world: &mut World, state: &mut EditorAppState, visible: bool) {
    state.visible = visible;
    set_node_visible(world, ROOT, visible);
    set_node_visible(world, MOBILE_ROOT, !visible);
    if let Some(mut dock) = world.get_resource_mut::<UiDockState>() {
        dock.enabled = visible;
    }
    if visible {
        if state.saved_camera.is_none() {
            state.saved_camera = world.get_resource::<ActiveCamera>().map(|active| active.0);
        }
        if let Some(camera) = state.saved_camera
            && state.saved_camera_aspect.is_none()
        {
            state.saved_camera_aspect = camera_aspect(world, camera);
        }
        if state.restore_grab.is_none() {
            state.restore_grab = world.get_resource::<CursorGrabState>().map(|state| state.0);
        }
        if state.saved_render.is_none()
            && let Some(settings) = world.get_resource::<RenderSettings>()
        {
            state.saved_render = Some((settings.render_scale, settings.adaptive_render_scale));
        }
        if let Some(mut settings) = world.get_resource_mut::<RenderSettings>() {
            settings.adaptive_render_scale = false;
        }
        set_cursor_grabbed(world, false);
        state.scene_view.activate_camera(world);
        if state.debug_docked {
            install_docked_debug_state(world, true);
        }
    } else {
        state.scene_view.exit_free_flight(world);
        if let Some(camera) = state.saved_camera {
            world.insert_resource(ActiveCamera(camera));
            if let Some(aspect) = state.saved_camera_aspect {
                set_camera_aspect(world, camera, aspect);
            }
            // The preview scene duplicates authored models and lights in the
            // shared world. Clear it while the editor is hidden so the game
            // scene (and its debug overlays) is not drawn over or alongside
            // editor preview entities. The next show resynchronizes it.
            state.scene_view.hide_content(world);
        }
        if state.restore_grab.take().is_some_and(|grabbed| grabbed) {
            set_cursor_grabbed(world, true);
        }
        if let Some((scale, adaptive)) = state.saved_render.take()
            && let Some(mut settings) = world.get_resource_mut::<RenderSettings>()
        {
            settings.render_scale = scale;
            settings.adaptive_render_scale = adaptive;
        }
        world.insert_resource(UiViewportRect::default());
        set_modal_visible(world, HELP_SHORTCUTS, false);
        set_modal_visible(world, HELP_ABOUT, false);
        if let Some(mut bar) = world.get_resource_mut::<UiMenuBar>() {
            bar.close();
        }
        if state.debug_docked {
            if let Some(mut debug) = world.get_resource_mut::<ignit_debug_ui::state::DebugUiState>()
            {
                debug.next_visible = false;
                debug.visible = false;
            }
            hide_debug_root(world);
        }
    }
}

fn set_cursor_grabbed(world: &mut World, grabbed: bool) {
    if let Some(mut state) = world.get_resource_mut::<CursorGrabState>() {
        state.0 = grabbed;
    }
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.0.push(EngineEvent::CursorGrabbed(grabbed));
        events.0.push(EngineEvent::CursorVisible(!grabbed));
    }
}

fn camera_aspect(world: &World, entity: Entity) -> Option<f32> {
    world
        .get_component_store::<ignit_ecs_bridge::CameraDescriptor>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|descriptor| descriptor.aspect)
        })
}

fn set_camera_aspect(world: &mut World, entity: Entity, aspect: f32) {
    if let Some(store) = world.get_component_store_mut::<ignit_ecs_bridge::CameraDescriptor>()
        && let Some(descriptor) = store.get_mut_store().get_component_mut(entity.index)
    {
        descriptor.aspect = aspect;
    }
    let _ = world.attach_component(&entity, ignit_ecs_bridge::CameraDirty(true));
}

fn set_node_visible(world: &mut World, id: &str, visible: bool) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let current = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(entity.index)
            .and_then(|style| style.visible)
    });
    if current == Some(visible) {
        return;
    }
    let mut style = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .unwrap_or_default();
    style.visible = Some(visible);
    let _ = world.attach_component(&entity, style);
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(dirty) = store.get_mut_store().get_component_mut(entity.index)
    {
        *dirty |= UiDirty::LAYOUT | UiDirty::PAINT;
    }
}

/// Raises the debug overlay above the editor chrome while the editor is open.
fn set_debug_layer(world: &mut World, active: bool) {
    let Some(entity) = ui_entity(world, DEBUG_ROOT) else {
        return;
    };
    if let Some(store) = world.get_component_store_mut::<UiView>()
        && let Some(view) = store.get_mut_store().get_component_mut(entity.index)
    {
        view.order = if active { 20 } else { 0 };
        view.offset.y = if active { 44.0 } else { 0.0 };
    }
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
        *current |= UiDirty::TEXT | UiDirty::LAYOUT;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_editor_keeps_docked_debug_state_hidden() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(ignit_debug_ui::state::DebugUiState::new(KeyCode::F1));
        world.insert_resource(ignit_ui::UiForest::default());

        install_docked_debug_state(&mut world, false);

        let debug = world
            .get_resource::<ignit_debug_ui::state::DebugUiState>()
            .unwrap();
        assert!(debug.root_managed);
        assert!(!debug.visible);
        assert!(!debug.next_visible);
    }

    #[test]
    fn chrome_has_panels_and_a_centre_viewport() {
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
        for id in [
            OUTLINER,
            OUTLINER_LIST,
            INSPECTOR_LIST,
            MODEL_PREVIEW,
            MODEL_PREVIEW_CONTENT,
            MODEL_PREVIEW_SUMMARY,
            MODEL_PREVIEW_MATERIALS,
            PREVIEW_IMPORT_PATH,
            PREVIEW_TARGET_EXTENT,
            PREVIEW_WIREFRAME,
        ] {
            assert!(forest.find(&id.into()).is_some(), "missing {id}");
        }
        let viewport = world.get_resource::<UiViewportRect>().unwrap();
        assert!(viewport.valid);
        assert!(viewport.width > 0.0);
        assert!(viewport.height > 0.0);
    }

    #[test]
    fn restored_layout_hides_windows_it_omits() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::tabs([OUTLINER]));
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        close_orphaned_windows(&mut world, false);

        let outliner = ui_entity(&world, OUTLINER).expect("outliner");
        let open = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(outliner.index)
                    .and_then(|widget| match &widget.spec {
                        ignit_ui::UiWidgetSpec::FloatingWindow { open, .. } => Some(*open),
                        _ => None,
                    })
            });
        assert_eq!(open, Some(true), "a docked window stays open");
    }

    #[test]
    fn help_dialogs_start_hidden_and_open_from_the_help_menu() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let mut state = EditorAppState::default();

        for id in [HELP_SHORTCUTS, HELP_ABOUT] {
            let entity = ui_entity(&world, id).unwrap_or_else(|| panic!("missing {id}"));
            let visible = world.get_component_store::<UiStyle>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .and_then(|style| style.visible)
            });
            assert_eq!(visible, Some(false));
        }

        open_help(&mut world, &mut state, HELP_SHORTCUTS);
        let entity = ui_entity(&world, HELP_SHORTCUTS).unwrap();
        let visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(entity.index)
                .and_then(|style| style.visible)
        });
        assert_eq!(visible, Some(true));
        assert!(set_modal_visible(&mut world, HELP_SHORTCUTS, false));
        let visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(entity.index)
                .and_then(|style| style.visible)
        });
        assert_eq!(visible, Some(false));
    }

    #[test]
    fn panel_shortcuts_toggle_open_debug_windows_closed() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let panel = UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::tabs([panel.clone()]));
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut debug = ignit_debug_ui::state::DebugUiState::new(KeyCode::F1);
        debug.next_panels[0] = true;
        world.insert_resource(debug);
        let mut state = EditorAppState::default();

        toggle_debug_panel(&mut world, &mut state, 0);

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.layout.contains(&panel));
        assert!(!dock.layout.has_viewport());
        assert_eq!(dock.layout.viewport_mode, ignit_ui::UiViewportMode::Closed);
        let debug = world
            .get_resource::<ignit_debug_ui::state::DebugUiState>()
            .unwrap();
        assert!(!debug.next_panels[0]);
    }

    #[test]
    fn restored_layout_marks_its_open_debug_panels() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let performance = UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.7,
            UiDockNode::viewport(),
            UiDockNode::tabs([performance.clone()]),
        ));
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut debug = ignit_debug_ui::state::DebugUiState::new(KeyCode::F1);
        debug.next_panels = [false; ignit_debug_ui::state::PANEL_COUNT];
        world.insert_resource(debug);

        install_docked_debug_state(&mut world, true);
        sync_docked_panel_flags(&mut world);

        let debug = world
            .get_resource::<ignit_debug_ui::state::DebugUiState>()
            .unwrap();
        assert!(
            debug.next_panels[0],
            "restored performance panel stays empty"
        );
        assert!(debug.next_panels[1..].iter().all(|open| !open));
        assert!(
            debug.is_next_panel_visible(ignit_debug_ui::state::PanelId::Performance),
            "the restored panel must refresh on the first frame"
        );
        assert!(!debug.is_next_panel_visible(ignit_debug_ui::state::PanelId::Console));
    }

    #[test]
    fn panel_shortcuts_flag_the_matching_debug_panel() {
        use ignit_debug_ui::state::{DebugUiState, PanelId};
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::viewport());
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let mut state = EditorAppState::default();

        // Editor shortcut order: F2 Performance, F3 Console, F4 Rendering,
        // F5 Animation, F7 Pipeline, F10 Audio.
        let expected = [
            PanelId::Performance,
            PanelId::Console,
            PanelId::Rendering,
            PanelId::Animation,
            PanelId::Pipeline,
            PanelId::Audio,
        ];

        for (index, panel) in expected.into_iter().enumerate() {
            let window = UiId::from(EDITOR_DEBUG_PANELS[index]);
            show_debug_panel(&mut world, &mut state, index);

            let debug = world.get_resource::<DebugUiState>().unwrap();
            for candidate in expected {
                assert_eq!(
                    debug.next_panels[candidate.index()],
                    candidate == panel,
                    "panel index {index} should only open {panel:?}"
                );
            }
            drop(debug);

            hide_debug_panel(
                &mut world,
                &mut state,
                index,
                &window,
                EDITOR_DEBUG_PANELS[index],
            );
            let debug = world.get_resource::<DebugUiState>().unwrap();
            assert!(debug.next_panels.iter().all(|open| !open));
        }
    }

    #[test]
    fn reopening_a_locked_panel_keeps_it_floating() {
        use ignit_debug_ui::state::{DebugUiState, PanelId};
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let performance = UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::viewport());
        dock.layout.set_locked(performance.clone(), true);
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let mut state = EditorAppState::default();

        show_debug_panel(&mut world, &mut state, 0);

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(
            !dock.layout.contains(&performance),
            "a pinned panel must not rejoin the dock when it is reopened"
        );
        drop(dock);
        let debug = world.get_resource::<DebugUiState>().unwrap();
        assert!(debug.next_panels[PanelId::Performance.index()]);
    }

    #[test]
    fn the_panel_shortcut_hides_a_floating_panel_instead_of_docking_it() {
        use ignit_debug_ui::state::{DebugUiState, PanelId};
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let performance = UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::viewport());
        dock.layout.set_locked(performance.clone(), true);
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut debug = DebugUiState::new(KeyCode::F1);
        debug.next_panels[PanelId::Performance.index()] = true;
        world.insert_resource(debug);
        let mut state = EditorAppState::default();

        toggle_debug_panel(&mut world, &mut state, 0);

        let debug = world.get_resource::<DebugUiState>().unwrap();
        assert!(
            !debug.next_panels[PanelId::Performance.index()],
            "the shortcut should close the floating panel"
        );
        drop(debug);
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.layout.contains(&performance));
    }

    #[test]
    fn panels_outside_the_restored_layout_stay_closed() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut debug = ignit_debug_ui::state::DebugUiState::new(KeyCode::F1);
        debug.next_panels[0] = true;
        world.insert_resource(debug);

        install_docked_debug_state(&mut world, true);
        sync_docked_panel_flags(&mut world);

        let debug = world
            .get_resource::<ignit_debug_ui::state::DebugUiState>()
            .unwrap();
        assert!(debug.next_panels.iter().all(|open| !open));
        assert!(!debug.is_next_panel_visible(ignit_debug_ui::state::PanelId::Performance));
    }

    #[test]
    fn a_panel_closed_from_its_title_bar_leaves_the_dock() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let performance = UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0]);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.7,
            UiDockNode::viewport(),
            UiDockNode::tabs([performance.clone()]),
        ));
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut debug = ignit_debug_ui::state::DebugUiState::new(KeyCode::F1);
        debug.next_panels[0] = false;
        world.insert_resource(debug);

        close_hidden_docked_panels(&mut world);

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.layout.contains(&performance));
        assert!(dock.layout.has_viewport());
    }

    #[test]
    fn view_menu_exposes_the_viewport_toggle() {
        let menus = editor_menus();
        let view = menus
            .iter()
            .find(|menu| menu.title == "View")
            .expect("View menu");
        assert!(view.items.iter().any(
            |item| item.label == "Viewport" && item.action.as_deref() == Some("view.viewport")
        ));
        assert!(view.items.iter().any(|item| item.label == "Float Viewport"
            && item.action.as_deref() == Some("view.viewport_float")));
    }

    #[test]
    fn debug_panels_open_while_the_viewport_is_floating() {
        use ignit_debug_ui::state::{DebugUiState, PanelId};
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.floating_viewport = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        world.insert_resource(dock);
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut state = EditorAppState::default();

        toggle_floating_viewport(&mut world, &mut state);
        assert!(
            world
                .get_resource::<UiDockState>()
                .unwrap()
                .viewport_floating()
        );

        show_debug_panel(&mut world, &mut state, 0);

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(
            dock.layout
                .contains(&UiId::from(ignit_debug_ui::EDITOR_PANEL_IDS[0])),
            "a floating viewport must not block opening debug panels"
        );
        drop(dock);
        let debug = world.get_resource::<DebugUiState>().unwrap();
        assert!(debug.next_panels[PanelId::Performance.index()]);
    }

    #[test]
    fn resetting_the_layout_restores_the_default_workspace() {
        use ignit_debug_ui::state::DebugUiState;
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.floating_viewport = true;
        dock.layout = UiDockLayout::new(UiDockNode::empty());
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        world.insert_resource(DebugUiState::new(KeyCode::F1));
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut state = EditorAppState::default();

        handle_menu_action(&mut world, &mut state, "view.reset_layout");

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(dock.layout.has_viewport());
        assert!(dock.layout.contains(&UiId::from(OUTLINER)));
        assert_eq!(dock.layout.viewport_mode, ignit_ui::UiViewportMode::Docked);
    }

    #[test]
    fn floating_the_viewport_toggles_docked_and_floating() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.floating_viewport = true;
        dock.layout = default_layout();
        world.insert_resource(dock);
        let mut state = EditorAppState::default();

        toggle_floating_viewport(&mut world, &mut state);
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(dock.viewport_floating());
        assert!(!dock.layout.has_viewport());
        drop(dock);

        toggle_floating_viewport(&mut world, &mut state);
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.viewport_floating());
        assert!(dock.layout.has_viewport());
    }

    #[test]
    fn closing_and_reopening_the_viewport_updates_the_dock_layout() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.floating_viewport = true;
        dock.layout = default_layout();
        world.insert_resource(dock);
        let mut state = EditorAppState::default();

        toggle_viewport(&mut world, &mut state);
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(!dock.layout.has_viewport());
        assert_eq!(dock.layout.viewport_mode, ignit_ui::UiViewportMode::Closed);
        drop(dock);

        toggle_viewport(&mut world, &mut state);
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(dock.layout.has_viewport());
        assert_eq!(dock.layout.viewport_mode, ignit_ui::UiViewportMode::Docked);
    }

    #[test]
    fn a_closed_viewport_has_no_preview_rect() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout.viewport_mode = ignit_ui::UiViewportMode::Closed;
        dock.regions.leaves.push(ignit_ui::UiDockRegion {
            path: Vec::new(),
            rect: UiRect::new(0.0, 0.0, 100.0, 100.0),
            tabs: Vec::new(),
            active: 0,
            is_viewport: false,
            viewport_active: false,
        });
        world.insert_resource(dock);
        world.insert_resource(UiViewportRect::default());

        assert!(viewport_rect(&world).is_none());
    }

    #[test]
    fn default_layout_has_one_left_scene_panel_without_an_ecs_duplicate() {
        let layout = default_layout();
        let regions = layout.regions(UiRect::new(0.0, 0.0, 1440.0, 900.0));
        let outliner = regions
            .leaves
            .iter()
            .find(|leaf| leaf.tabs.iter().any(|window| window.as_str() == OUTLINER))
            .expect("scene panel leaf");
        let viewport = regions.viewport.expect("viewport");
        assert!(outliner.rect.x + outliner.rect.width <= viewport.x + 0.01);
        assert!(
            !EDITOR_DEBUG_PANELS.contains(&ignit_debug_ui::EDITOR_PANEL_IDS[4]),
            "the ECS debug panel duplicates the scene panel"
        );
        let menus = editor_menus();
        let view = menus
            .iter()
            .find(|menu| menu.title == "View")
            .expect("View menu");
        let debug = view
            .items
            .iter()
            .find(|item| item.label == "Debug Panels")
            .expect("Debug Panels submenu");
        assert!(!debug.children.iter().any(|item| item.label == "ECS"));
    }

    #[test]
    fn editor_menu_exposes_file_and_view_entries() {
        let menus = editor_menus();
        assert!(menus.iter().any(|menu| menu.title == "File"));
        let view = menus
            .iter()
            .find(|menu| menu.title == "View")
            .expect("View menu");
        assert!(view.items.iter().any(|item| item.label == "Scene Panel"));
        assert!(
            view.items
                .iter()
                .any(|item| item.label == "Debug Panels" && !item.children.is_empty())
        );
    }

    #[test]
    fn model_preview_menu_opens_the_dock_panel() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        let mut state = EditorAppState::default();

        handle_menu_action(&mut world, &mut state, "view.model_preview");

        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(dock.layout.contains(&UiId::from(MODEL_PREVIEW)));
        assert_eq!(state.status, "Model Preview");
    }

    #[test]
    fn preview_material_edits_and_fit_update_the_selected_model() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        let mut document = starter_scene();
        let id = document.add_model_from_path("Models/Test.glb").unwrap();
        shell.open_document(Box::new(document), None);
        shell.select_one(id);
        world.insert_resource(shell);
        let mut state = EditorAppState {
            preview_data: Some(ModelPreviewData {
                path: "Models/Test.glb".into(),
                parts: Vec::new(),
                vertex_count: 0,
                triangle_count: 0,
                materials: vec![ignit_scene_editor::MaterialPreview {
                    part: 0,
                    slot: 0,
                    name: Some("Paint".into()),
                }],
                bounds_min: [0.0, 0.0, 0.0],
                bounds_max: [2.0, 4.0, 6.0],
                errors: Vec::new(),
            }),
            preview_selected_material: 0,
            preview_target_extent: "4".into(),
            ..Default::default()
        };

        fit_selected_model(&mut world, &mut state);
        apply_preview_material_property(&mut world, &mut state, "albedo", "#FF8000FF");
        apply_preview_material_property(&mut world, &mut state, "metallic", "0.75");
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        let model = document.selected_model_entry().unwrap();
        let scale = 4.0 / 6.0;
        assert!((model.transform.scale[0] - scale).abs() < 1.0e-5);
        assert!((model.transform.position[0] - -scale).abs() < 1.0e-5);
        assert!((model.transform.position[2] - -3.0 * scale).abs() < 1.0e-5);
        assert_eq!(model.material_overrides.len(), 1);
        match &model.material_overrides[0].material {
            SceneMaterial::Color {
                albedo, metallic, ..
            } => {
                assert!((albedo[0] - 1.0).abs() < 1.0e-5);
                assert!((albedo[1] - 128.0 / 255.0).abs() < 1.0e-3);
                assert!((metallic - 0.75).abs() < 1.0e-5);
            }
            other => panic!("expected colour override, got {other:?}"),
        }
        drop(shell);

        clear_preview_material(&mut world, &mut state);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        assert!(
            document
                .selected_model_entry()
                .unwrap()
                .material_overrides
                .is_empty()
        );
    }

    #[test]
    fn overlay_layouts_drop_debug_windows() {
        assert_eq!(
            mode_layout_path("layout.ron", true),
            "layout.standalone.ron"
        );
        assert_eq!(mode_layout_path("layout.ron", false), "layout.overlay.ron");
        let keep = editor_window_ids(false);
        assert!(!keep.contains(&UiId::from("debug_next_perf_window")));
        assert!(keep.contains(&UiId::from(OUTLINER)));
    }

    #[test]
    fn hide_restores_the_game_camera_aspect() {
        use ignit_ecs_bridge::CameraDescriptor;

        let mut world = World::new();
        ignit_ui::init(&mut world);
        let camera = world.spawn_entity();
        world
            .attach_component(
                &camera,
                CameraDescriptor {
                    label: "game".into(),
                    aspect: 1.5,
                    fovy: cgmath::Rad(45_f32.to_radians()),
                    projection_mode: Default::default(),
                    ortho_height: 10.0,
                    near: 0.1,
                    far: 100.0,
                    global_gamma: 2.2,
                },
            )
            .unwrap();
        world.insert_resource(ActiveCamera(camera));
        let mut state = EditorAppState {
            saved_camera: Some(camera),
            saved_camera_aspect: Some(1.5),
            ..Default::default()
        };

        set_editor_visible(&mut world, &mut state, true);
        set_editor_visible(&mut world, &mut state, false);

        assert_eq!(world.get_resource::<ActiveCamera>().unwrap().0, camera);
        let aspect = world
            .get_component_store::<CameraDescriptor>()
            .unwrap()
            .get_component(camera.index)
            .unwrap()
            .aspect;
        assert!((aspect - 1.5).abs() < 1.0e-6);
        assert!(!world.get_resource::<UiViewportRect>().unwrap().valid);
    }

    #[test]
    fn debug_panels_join_the_bottom_tab_group() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::split_with(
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
                    UiDockNode::tabs(ignit_debug_ui::EDITOR_PANEL_IDS),
                ),
                UiDockNode::leaf("other"),
            ),
        ));
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        world.insert_resource(dock);

        let mut root = build_root(1440.0, 900.0);
        for id in ignit_debug_ui::EDITOR_PANEL_IDS {
            root.children.push(
                UiDocumentNode::new(id)
                    .layout(UiLayout::default().absolute().size(200.0, 150.0))
                    .widget(ignit_ui::UiWidgetSpec::FloatingWindow {
                        title: id.to_string(),
                        open: true,
                    })
                    .style(UiStyle::default().class("panel")),
            );
        }
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let forest = world.get_resource::<UiForest>().unwrap();
        let docked = world.get_component_store::<ignit_ui::UiDocked>().unwrap();
        for id in ignit_debug_ui::EDITOR_PANEL_IDS {
            let entity = forest
                .find(&id.into())
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(
                docked.get_component(entity.index).is_some(),
                "{id} was not docked"
            );
        }
        let viewport = world.get_resource::<UiViewportRect>().unwrap();
        assert!(viewport.valid && viewport.height < 900.0);
    }

    #[test]
    fn undo_history_is_scoped_to_each_document() {
        let mut shell = EditorShell::new();
        let scene = shell.open_document(Box::new(starter_scene()), None);
        let ui = shell.open_document(Box::new(starter_ui()), None);

        assert!(shell.activate(scene));
        shell.run_command(EditorCommand::AddItem).unwrap();
        assert!(shell.can_undo());
        assert!(!shell.can_redo());

        assert!(shell.activate(ui));
        assert!(!shell.can_undo());
        assert!(!shell.can_redo());

        shell.run_command(EditorCommand::AddItem).unwrap();
        assert!(shell.can_undo());
        let label = shell.undo().unwrap();
        assert!(label.is_some());
        assert!(!shell.can_undo());

        assert!(shell.activate(scene));
        assert!(shell.can_undo());
        let label = shell.undo().unwrap();
        assert!(label.is_some());
        assert!(!shell.can_undo());
    }

    #[test]
    fn starter_documents_are_both_editable() {
        let scene = starter_scene();
        assert_eq!(scene.kind(), "scene");
        assert!(!scene.outliner().is_empty());

        let ui = starter_ui();
        assert_eq!(ui.kind(), "ui");
        assert!(!ui.outliner().is_empty());
    }

    #[test]
    fn inspector_events_edit_and_undo_the_active_document() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut shell = EditorShell::new();
        let ui = shell.open_document(Box::new(starter_ui()), None);
        let scene = shell.open_document(Box::new(starter_scene()), None);
        assert!(shell.activate(ui));
        let root = shell
            .outliner()
            .first()
            .map(|row| row.id.clone())
            .expect("starter screen has a root");
        shell.select_one(root);
        let property = shell
            .properties()
            .into_iter()
            .find(|property| matches!(property.kind, PropertyKind::Number { .. }))
            .expect("root has a numeric layout property");
        let property_id = property.id.clone();
        let property_kind = property.kind.clone();
        let before = property.value.number().unwrap_or_default();
        let next = if (before - 321.0).abs() < 0.5 {
            654.0
        } else {
            321.0
        };
        let mut state = EditorAppState {
            scene_document: scene,
            ui_document: ui,
            ..Default::default()
        };
        state
            .inspector_kinds
            .insert(property_id.clone(), property_kind);
        world.insert_resource(shell);

        let event = UiEvent::Submit {
            entity: Entity::new(0, 0),
            id: format!("{INSPECTOR_PREFIX}{property_id}").into(),
            value: chrome::format_number(next),
        };
        handle_events(&mut world, &mut state, &[event]);

        let after = world
            .get_resource::<EditorShell>()
            .unwrap()
            .properties()
            .into_iter()
            .find(|candidate| candidate.id == property_id)
            .and_then(|candidate| candidate.value.number())
            .unwrap_or_default();
        assert!(
            (after - next).abs() < 1.0e-6,
            "expected {next}, got {after}"
        );
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .commit_pending("Edit");
        assert!(world.get_resource::<EditorShell>().unwrap().can_undo());
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .undo()
            .unwrap();
        let restored = world
            .get_resource::<EditorShell>()
            .unwrap()
            .properties()
            .into_iter()
            .find(|candidate| candidate.id == property_id)
            .and_then(|candidate| candidate.value.number())
            .unwrap_or_default();
        assert!((restored - before).abs() < 1.0e-6);
    }
}
