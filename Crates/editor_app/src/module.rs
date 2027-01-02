//! Unified editor module: one shell, one chrome, and a document-aware centre.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cgmath::Point2;
use ignit_2d::{Camera2D, Scene2DShape};
use ignit_app::{Module, RenderSettings, UiSystem};
use ignit_audio::{AudioAnalysis, AudioClipHandle, AudioInspection};
use ignit_ecs::{Entity, World};
use ignit_ecs_bridge::{
    ActiveCamera, ActiveCamera2D, Camera2DComponent, CursorGrabState, CursorIcon, DeltaTime,
    EngineEvent, EngineEvents, InputCapture, Shape2D, Transform2D, WindowScaleFactor,
};
use ignit_editor::{
    Diagnostic, DocumentId, EditorCommand, EditorDocument, EditorProject, EditorShell,
    PreviewSurface, PropertyDescriptor, PropertyKind, Selection,
};
use ignit_procgeo::scene::{SceneBuilder, SceneMaterial, SceneShape, TransformDef};
use ignit_scene_document::{
    ComposedScene, Scene2DEditorDocument, SceneDocument, SceneDocumentError, SceneDocumentSource,
    SceneKind, SceneOverlaySource, SpawnedUiLayer, apply_ui_layer_views, compose_resolved_scene,
    resolve_scene_document_data, spawn_resolved_ui_layers,
};
use ignit_scene_editor::{
    EmbeddedTexturePreview, MaterialPreview, ModelPreviewData, ModelThumbnailAnimation,
    SceneEditorDocument, SceneTransformTool, SceneViewport, TransformOrientation,
    ViewportCameraMode, ViewportPick, inspect_material_preview, inspect_model,
    render_model_thumbnail, render_model_thumbnail_animation,
};
use ignit_shader_pbr::{
    PbrAlphaMode, PbrChannelMode, PbrColorChannelOverride, PbrMaterialOverride,
    PbrMaterialSnapshot, PbrScalarChannelOverride, PbrTextureChannelOverride, PbrTextureInfo,
    inspect_pbr_material,
};
use ignit_ui::{
    FLOATING_VIEWPORT_BODY, UiBuilder, UiColor, UiComputed, UiDimension, UiDirty, UiDockAxis,
    UiDockLayout, UiDockNode, UiDockSide, UiDockState, UiDocument, UiDocumentNode,
    UiDropdownExtras, UiEdges, UiEmbeddedTexture, UiEmbeddedTextures, UiEvent, UiForest,
    UiFrameInput, UiHandle, UiId, UiImage, UiImageStyle, UiInputCapture, UiInputState, UiKey,
    UiLayout, UiLengthPercentage, UiMenu, UiMenuBar, UiMenuItem, UiModifiers, UiNotification,
    UiNotificationSeverity, UiNotifications, UiPaintOrder, UiPoint, UiRect, UiSize, UiStyle,
    UiText, UiTextStyle, UiThemes, UiView, UiViewportRect,
};
use ignit_ui_editor::UiEditorDocument;
use ignit_ui_editor::canvas::{self, CanvasDrag};
use ignit_ui_editor::{chrome, color_picker};
use winit::keyboard::KeyCode;

use crate::audio_preview::{
    AudioPreview, AudioPreviewState, audio_events_available, send_preview_play, send_preview_stop,
    set_inspection_preview,
};
use crate::physics_preview;
use crate::project_explorer::{
    AssetFolder, AssetKind, DropAction, DropTargetKind, ProjectAssetIndex, ProjectExplorerItem,
    TEXTURE_CHANNELS, copy_asset_path, create_asset_folder, delete_asset_path, move_asset_path,
    rename_asset_path, resolve_drop,
};

const ROOT: &str = "editor_app_root";
const VIEWPORT_TABS: &str = "editor_app_viewport_tabs";
const DOC_TAB_PREFIX: &str = "editor_app_doc_tab_";
const DOC_TAB_CLOSE_PREFIX: &str = "editor_app_doc_tab_close_";
const VIEWPORT_TAB_HEIGHT: f32 = 30.0;
const VIEWPORT_TABS_PAINT_ORDER: i32 = 1_510_000_000;
const UNSAVED_DIALOG: &str = "editor_app_unsaved_dialog";
const UNSAVED_MESSAGE: &str = "editor_app_unsaved_message";
const UNSAVED_SAVE: &str = "editor_app_unsaved_save";
const UNSAVED_DISCARD: &str = "editor_app_unsaved_discard";
const UNSAVED_CANCEL: &str = "editor_app_unsaved_cancel";
const OUTLINER_ACTIONS: &str = "editor_app_outliner_actions";
const TOPBAR: &str = "editor_app_topbar";
const TOPBAR_HEIGHT: f32 = 44.0;
const TOPBAR_PAINT_ORDER: i32 = 900_000;
const GLOBAL_SAVE_BUTTON: &str = "editor_app_global_save";
const GLOBAL_CLOSE_BUTTON: &str = "editor_app_global_close";
const OUTLINER: &str = "editor_app_outliner";
const OUTLINER_BODY: &str = "editor_app_outliner_body";
const INSPECTOR_BODY: &str = "editor_app_inspector_body";
const OUTLINER_LIST: &str = "editor_app_outliner_list";
const INSPECTOR_LIST: &str = "editor_app_inspector_list";
const SELECTION_MARKER: &str = "editor_app_selection_marker";
const UI_SELECTION_OUTLINE: &str = "editor_app_ui_selection_outline";
const UI_SELECTION_OUTLINE_PAINT_ORDER: i32 = 1_520_000_000;
const SCENE_2D_SELECTION_OUTLINE: &str = "editor_app_scene_2d_selection_outline";
const SCENE_2D_CAMERA_MARKER: &str = "editor_app_scene_2d_camera_marker";
const SCENE_LAYER_2D_OUTLINE: &str = "editor_app_scene_layer_2d_outline";
const SCENE_UI_LAYERS: &str = "editor_app_scene_ui_layers";
const SCENE_UI_LAYER_PREFIX: &str = "editor_app_scene_layer_";
const SCENE_UI_LAYER_ORDER: i32 = -1;
const STATUS: &str = "editor_app_status";
const MENU_BAR: &str = "editor_app_menu";
const HELP_SHORTCUTS: &str = "editor_app_help_shortcuts";
const HELP_ABOUT: &str = "editor_app_help_about";
const OUTLINER_PREFIX: &str = "editor_app_outliner_";
const OUTLINER_TOGGLE_PREFIX: &str = "editor_app_outliner_toggle_";
const OUTLINER_CONTEXT_MENU: &str = "editor_app_outliner_context_menu";
const OUTLINER_CONTEXT_ADD: &str = "editor_app_outliner_context_add";
const OUTLINER_CONTEXT_ADD_GROUP: &str = "editor_app_outliner_context_add_group";
const OUTLINER_CONTEXT_GROUP: &str = "editor_app_outliner_context_group";
const OUTLINER_CONTEXT_UNGROUP: &str = "editor_app_outliner_context_ungroup";
const OUTLINER_CONTEXT_MOVE_ROOT: &str = "editor_app_outliner_context_move_root";
const OUTLINER_CONTEXT_MOVE_GROUP_PREFIX: &str = "editor_app_outliner_context_move_group:";
const OUTLINER_CONTEXT_DUPLICATE: &str = "editor_app_outliner_context_duplicate";
const OUTLINER_CONTEXT_DELETE: &str = "editor_app_outliner_context_delete";
const OUTLINER_CONTEXT_MIN_WIDTH: f32 = 132.0;
const OUTLINER_CONTEXT_MAX_WIDTH: f32 = 360.0;
const INSPECTOR_PREFIX: &str = "editor_app_inspector_";
const COLOR_PICKER_PREFIX: &str = "editor_app_color_picker";
const UI_PREVIEW: &str = "editor_app_ui_preview";
const TRANSFORM_TOOLBAR: &str = "editor_app_transform_toolbar";
const ORIENTATION_TOOLBAR: &str = "editor_app_orientation_toolbar";
const PHYSICS_TOOLBAR: &str = "editor_app_physics_toolbar";
const PHYSICS_TOGGLE: &str = "editor_app_physics_toggle";
const PHYSICS_ICON_TEXTURE_KEY: &str = "embed:ignit_editor_physics_icon";
const TRANSFORM_TOOLTIP: &str = "editor_app_transform_tooltip";
const ORIENTATION_BUTTON_PREFIX: &str = "editor_app_orientation_";
const TRANSFORM_TOOLBAR_WIDTH: f32 = 124.0;
const ORIENTATION_TOOLBAR_WIDTH: f32 = 124.0;
const ORIENTATION_TOOLBAR_2D_WIDTH: f32 = 84.0;
const PHYSICS_TOOLBAR_WIDTH: f32 = 44.0;
const TRANSFORM_TOOLBAR_GAP: f32 = 18.0;
const TRANSFORM_HUD: &str = "editor_app_transform_hud";
const OBJECT_SETTINGS: &str = "editor_app_object_settings";
const OBJECT_SETTINGS_SCROLL: &str = "editor_app_object_settings_scroll";
const OBJECT_SETTINGS_LIST: &str = "editor_app_object_settings_list";
const OBJECT_SETTINGS_TITLE: &str = "editor_app_object_settings_title";
const MODEL_PREVIEW: &str = "editor_app_model_preview";
const MODEL_PREVIEW_CONTENT: &str = "editor_app_model_preview_content";
const MODEL_PREVIEW_SUMMARY: &str = "editor_app_preview_summary";
const MODEL_PREVIEW_MATERIALS: &str = "editor_app_preview_materials";
const MODEL_PREVIEW_MATERIAL_EDITOR: &str = "editor_app_preview_material_editor";
const ADD_SHAPE_WINDOW: &str = "editor_app_add_shape";
const ADD_SHAPE_CONTENT: &str = "editor_app_add_shape_content";
const ADD_SHAPE_2D_WINDOW: &str = "editor_app_add_shape_2d";
const ADD_SHAPE_2D_CONTENT: &str = "editor_app_add_shape_2d_content";
const ADD_SHAPE_2D_KIND: &str = "editor_app_add_shape_2d_kind";
const ADD_SHAPE_2D_EDGES: &str = "editor_app_add_shape_2d_edges";
const ADD_SHAPE_2D_WIDTH: &str = "editor_app_add_shape_2d_width";
const ADD_SHAPE_2D_HEIGHT: &str = "editor_app_add_shape_2d_height";
const ADD_SHAPE_2D_COLOR: &str = "editor_app_add_shape_2d_color";
const ADD_SHAPE_2D_LABEL: &str = "editor_app_add_shape_2d_label";
const ADD_SHAPE_2D_BUTTON: &str = "editor_app_add_shape_2d_add";
const ADD_SHAPE_2D_GROUP_BUTTON: &str = "editor_app_add_shape_2d_group";
const ADD_SHAPE_2D_CAMERA_BUTTON: &str = "editor_app_add_shape_2d_camera";
const ADD_SHAPE_2D_PHYSICS_BUTTON: &str = "editor_app_add_shape_2d_physics";
const ADD_SHAPE_2D_OPTIONS: [(&str, &str); 4] = [
    ("Rect", "Rect"),
    ("Triangle", "Triangle"),
    ("Circle", "Circle"),
    ("Polygon", "Polygon"),
];
const IMPORT_MODEL_WINDOW: &str = "editor_app_import_model";
const IMPORT_MODEL_CONTENT: &str = "editor_app_import_model_content";
const ADD_IMPORT_STATUS: &str = "editor_app_import_status";
const ADD_IMPORT_SHAPE_KIND: &str = "editor_app_add_shape_kind";
const ADD_MATERIAL_EDITOR: &str = "editor_app_add_import_material_editor";
const ADD_MATERIAL_CLEAR: &str = "editor_app_add_import_material_clear";
const ADD_CHANNEL_PREFIX: &str = "editor_app_add_import_channel_";
const ADD_IMPORT_ASSET_DROPDOWN: &str = "editor_app_add_import_path";
const ADD_IMPORT_BROWSE_BUTTON: &str = "editor_app_add_import_browse";
const ADD_SHAPE_BUTTON: &str = "editor_app_add_import_add_shape";
const ADD_IMPORT_BUTTON: &str = "editor_app_add_import_import";
const ADD_IMPORT_REFRESH_BUTTON: &str = "editor_app_add_import_refresh";
const OUTLINER_ADD_BUTTON: &str = "editor_app_open_add_import";
const OUTLINER_GROUP_BUTTON: &str = "editor_app_add_group";
const OUTLINER_IMPORT_BUTTON: &str = "editor_app_open_import_model";
const OBJECT_SETTINGS_DESELECT_BUTTON: &str = "editor_app_object_settings_deselect";
const OUTLINER_OUTER_SCROLL: &str = "editor_app_outliner_scroll";
const OUTLINER_FRAME: &str = "editor_app_outliner_body_frame";
const SCENE_SEARCH: &str = "editor_app_scene_search";
const SCENE_SEARCH_CLEAR: &str = "editor_app_scene_search_clear";
const PROJECT_EXPLORER: &str = "editor_app_project_explorer";
const PROJECT_EXPLORER_FRAME: &str = "editor_app_project_explorer_content_frame";
const PROJECT_EXPLORER_SCROLL: &str = "editor_app_project_explorer_scroll";
const PROJECT_EXPLORER_TREE_SCROLL: &str = "editor_app_project_tree_scroll";
const PROJECT_EXPLORER_TREE: &str = "editor_app_project_tree";
const PROJECT_EXPLORER_GRID_SCROLL: &str = "editor_app_project_grid_scroll";
const PROJECT_EXPLORER_GRID: &str = "editor_app_project_grid";
const PROJECT_EXPLORER_BREADCRUMBS: &str = "editor_app_project_breadcrumbs";
const PROJECT_EXPLORER_SEARCH: &str = "editor_app_project_search";
const PROJECT_EXPLORER_SEARCH_CLEAR: &str = "editor_app_project_search_clear";
const PROJECT_EXPLORER_REFRESH: &str = "editor_app_project_refresh";
const PROJECT_EXPLORER_RENAME_DIALOG: &str = "editor_app_project_rename_dialog";
const PROJECT_EXPLORER_RENAME_LABEL: &str = "editor_app_project_rename_caption";
const PROJECT_EXPLORER_RENAME_INPUT: &str = "editor_app_project_rename_input";
const PROJECT_EXPLORER_RENAME_CONFIRM: &str = "editor_app_project_rename_confirm";
const PROJECT_EXPLORER_RENAME_CANCEL: &str = "editor_app_project_rename_cancel";
const PROJECT_EXPLORER_CONTEXT_MENU: &str = "editor_app_project_context_menu";
const PROJECT_EXPLORER_CONTEXT_OPEN: &str = "editor_app_project_context_open";
const PROJECT_EXPLORER_CONTEXT_NEW_FOLDER: &str = "editor_app_project_context_new_folder";
const PROJECT_EXPLORER_CONTEXT_RENAME: &str = "editor_app_project_context_rename";
const PROJECT_EXPLORER_CONTEXT_DELETE: &str = "editor_app_project_context_delete";
const PROJECT_EXPLORER_CONTEXT_CUT: &str = "editor_app_project_context_cut";
const PROJECT_EXPLORER_CONTEXT_COPY: &str = "editor_app_project_context_copy";
const PROJECT_EXPLORER_CONTEXT_PASTE: &str = "editor_app_project_context_paste";
const PROJECT_EXPLORER_CONTEXT_MIN_WIDTH: f32 = 112.0;
const PROJECT_EXPLORER_CONTEXT_MAX_WIDTH: f32 = 260.0;
const PROJECT_EXPLORER_CONTEXT_CHAR_WIDTH: f32 = 7.0;
const PROJECT_EXPLORER_CONTEXT_CHROME_WIDTH: f32 = 28.0;
const PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT: f32 = 24.0;
const PROJECT_EXPLORER_CONTEXT_PADDING: f32 = 6.0;
const PROJECT_EXPLORER_CONTEXT_GAP: f32 = 1.0;
const PROJECT_ANIMATION_TARGET_FPS: f32 = 24.0;
const PROJECT_ANIMATION_MIN_FRAMES: u32 = 12;
const PROJECT_ANIMATION_MAX_FRAMES: u32 = 120;
const PROJECT_EXPLORER_STATUS: &str = "editor_app_project_status";
const PROJECT_EXPLORER_FOLDER_PREFIX: &str = "editor_app_project_folder_";
const PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX: &str = "editor_app_project_folder_toggle_";
const PROJECT_EXPLORER_CARD_PREFIX: &str = "editor_app_project_card_";
const PROJECT_EXPLORER_CRUMB_PREFIX: &str = "editor_app_project_crumb_";
const PROJECT_EXPLORER_PICKER_BAR: &str = "editor_app_project_picker_bar";
const PROJECT_EXPLORER_PICKER_LABEL: &str = "editor_app_project_picker_label";
const PROJECT_EXPLORER_PICKER_CANCEL: &str = "editor_app_project_picker_cancel";
const ASSET_DRAG_GHOST: &str = "editor_app_asset_drag_ghost";
const PROJECT_ASSET_REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const PREVIEW_TARGET_PREFIX: &str = "editor_app_preview_target_";
const PREVIEW_CHANNEL_PREFIX: &str = "editor_app_preview_channel_";
const PREVIEW_CHANNEL_ZOOM: &str = "editor_app_preview_channel_zoom";
const PREVIEW_CHANNEL_THUMB_SIZE: f32 = 24.0;
const PREVIEW_CHANNEL_ZOOM_SIZE: f32 = 320.0;
const PREVIEW_ZOOM_PAINT_ORDER: i32 = 1_500_000_000;
const PREVIEW_ADJUST_PREFIX: &str = "editor_app_preview_adjust_";
const DEBUG_ROOT: &str = "debug_next_root";
const MOBILE_ROOT: &str = "editor_app_mobile_root";
const MOBILE_TOGGLE: &str = "editor_app_mobile_toggle";

/// Debug panels hosted by the editor in menu/shortcut order.
///
/// The ECS panel complements the document-backed Outliner and Inspector: it
/// lists every attached ECS component and read-only field preview, which is
/// useful for checking realization and animation state directly.
const EDITOR_DEBUG_PANELS: [&str; 7] = [
    ignit_debug_ui::EDITOR_PANEL_IDS[0],
    ignit_debug_ui::EDITOR_PANEL_IDS[1],
    ignit_debug_ui::EDITOR_PANEL_IDS[2],
    ignit_debug_ui::EDITOR_PANEL_IDS[3],
    ignit_debug_ui::EDITOR_PANEL_IDS[4],
    ignit_debug_ui::EDITOR_PANEL_IDS[5],
    ignit_debug_ui::EDITOR_PANEL_IDS[6],
];

/// Document mode rendered in the centre viewport.
///
/// Modes are detected from file extensions rather than fixed startup fields,
/// so additional document kinds (such as a future 2D scene format) can join
/// the same tabbed editor shell without changing the workspace layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorDocumentMode {
    /// Procedural 3D scene document.
    Scene3d,
    /// 2D scene document. The format is reserved for a separate editor crate.
    Scene2d,
    /// UI `.ui.*` document.
    Ui,
}

impl EditorDocumentMode {
    /// Detects the document mode from a file path.
    ///
    /// UI documents are recognized by their `.ui.*` suffix, 2D scenes by a
    /// future `.scene2d.*` suffix, and everything else uses the 3D scene
    /// loader. Unknown extensions still parse according to the document
    /// format fallback in `ignit_serialization`.
    pub fn from_path(path: &str) -> Self {
        let lower = path.replace('\\', "/").to_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        if [".ui.ron", ".ui.json", ".ui.toml", ".ui.yaml", ".ui.yml"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            return Self::Ui;
        }
        if [
            ".scene2d.ron",
            ".scene2d.json",
            ".scene2d.toml",
            ".scene2d.yaml",
            ".scene2d.yml",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
        {
            return Self::Scene2d;
        }
        Self::Scene3d
    }

    /// Detects the mode from an open document implementation.
    pub fn from_document(document: &dyn EditorDocument) -> Option<Self> {
        if document.as_any().is::<UiEditorDocument>() {
            return Some(Self::Ui);
        }
        if document.as_any().is::<Scene2DEditorDocument>() {
            return Some(Self::Scene2d);
        }
        if document.as_any().is::<SceneEditorDocument>() {
            return Some(Self::Scene3d);
        }
        None
    }

    /// Whether the mode renders through a scene viewport.
    pub fn is_scene(self) -> bool {
        matches!(self, Self::Scene3d | Self::Scene2d)
    }

    /// Whether the mode is the 3D scene viewport.
    pub fn is_scene3d(self) -> bool {
        matches!(self, Self::Scene3d)
    }

    /// Whether the mode renders through the UI preview canvas.
    pub fn is_ui(self) -> bool {
        matches!(self, Self::Ui)
    }
}

/// Configuration for the unified editor application.
#[derive(Clone, Debug)]
pub struct EditorAppSettings {
    /// Project title shown in the editor shell.
    pub title: String,
    /// Single document opened at startup. Its extension selects the document
    /// mode (scene or UI). `None` starts with an empty workspace.
    pub initial_document: Option<String>,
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

/// Environment variable that requests editor mode on startup.
pub const EDITOR_MODE_ENV: &str = "IGNIT_EDITOR";

/// Whether the current process was launched with editor mode requested.
///
/// Projects opened through the editor launcher run with `IGNIT_EDITOR=1`
/// (or `ignit run --editor`), which starts [`EditorAppModule`] visible even
/// when its [`EditorAppSettings::start_visible`] is `false`. The `F1` toggle
/// keeps working normally after startup.
pub fn editor_mode_requested() -> bool {
    editor_mode_flag(std::env::var(EDITOR_MODE_ENV).ok().as_deref())
}

fn editor_mode_flag(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        let value = value.trim();
        !value.is_empty()
            && !value.eq_ignore_ascii_case("0")
            && !value.eq_ignore_ascii_case("false")
    })
}

impl Default for EditorAppSettings {
    fn default() -> Self {
        Self {
            title: "Ignit Editor".to_string(),
            initial_document: None,
            layout_path: Some("editor_app_layout.ron".to_string()),
            view_width: 1440.0,
            view_height: 900.0,
            toggle_key: None,
            start_visible: true,
            manage_debug_ui: false,
        }
    }
}

#[derive(Clone, Debug)]
struct AddShape2DState {
    kind: usize,
    edges: String,
    width: String,
    height: String,
    color: String,
    label: String,
}

impl Default for AddShape2DState {
    fn default() -> Self {
        Self {
            kind: 0,
            edges: "6".to_string(),
            width: "1.0".to_string(),
            height: "1.0".to_string(),
            color: "#FFFFFFFF".to_string(),
            label: "New shape".to_string(),
        }
    }
}

/// Per-tab state kept while a document is not active.
#[derive(Clone, Debug, Default)]
struct DocumentViewState {
    scene_view: Option<SceneViewport>,
    scene2d_view: Option<Scene2DViewState>,
    fly_mode: bool,
    preview: PreviewSurface,
    outliner_expanded: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene2DGizmoHandle {
    MoveX,
    MoveY,
    MoveCenter,
    Rotate,
    ScaleX,
    ScaleY,
    ScaleCenter,
}

#[derive(Clone, Debug)]
struct Scene2DGizmoDrag {
    handle: Scene2DGizmoHandle,
    start_world: [f32; 2],
    pivot: [f32; 2],
    base_transforms: Vec<(String, ignit_2d::Scene2DTransform)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene2DModalTool {
    Grab,
    Rotate,
    Scale,
}

#[derive(Clone, Debug)]
struct Scene2DModalTransform {
    tool: Scene2DModalTool,
    axis: Option<char>,
    buffer: String,
    value: f32,
    pivot: [f32; 2],
    start_world: [f32; 2],
    base_transforms: Vec<(String, ignit_2d::Scene2DTransform)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Scene2DCameraMode {
    #[default]
    Editor,
    Scene,
}

/// Orbit-independent editor view over a 2D scene document.
#[derive(Clone, Debug)]
struct Scene2DViewState {
    eye: [f32; 2],
    zoom: f32,
    initialized: bool,
    camera_mode: Scene2DCameraMode,
    tool: SceneTransformTool,
    orientation: TransformOrientation,
    hover_handle: Option<Scene2DGizmoHandle>,
    pan: Option<UiPoint>,
    drag: Option<Scene2DDrag>,
    gizmo_drag: Option<Scene2DGizmoDrag>,
    modal: Option<Scene2DModalTransform>,
    isolated: Option<String>,
}

impl Default for Scene2DViewState {
    fn default() -> Self {
        Self {
            eye: [0.0, 0.0],
            zoom: 100.0,
            initialized: false,
            camera_mode: Scene2DCameraMode::Editor,
            tool: SceneTransformTool::Move,
            orientation: TransformOrientation::World,
            hover_handle: None,
            pan: None,
            drag: None,
            gizmo_drag: None,
            modal: None,
            isolated: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Scene2DDrag {
    id: String,
    pointer_world: [f32; 2],
    base_transforms: Vec<(String, ignit_2d::Scene2DTransform)>,
}

#[derive(Clone, Copy, Debug)]
enum Scene2DPhysicsAction {
    Play,
    Pause,
    Reset,
    Step,
}

#[derive(Clone, Copy, Debug)]
struct EditorManagedScene2D;

#[derive(Clone, Debug, PartialEq, Eq)]
enum UnsavedAction {
    CloseDocument(DocumentId),
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UnsavedPrompt {
    action: UnsavedAction,
}

/// Persistent per-frame editor state.
#[derive(Clone, Debug)]
pub struct EditorAppState {
    /// The reusable 3D scene viewport used while a scene document is active.
    pub scene_view: SceneViewport,
    scene2d_view: Scene2DViewState,
    scene2d_preview_entities: Vec<Entity>,
    scene2d_physics_playing: bool,
    scene3d_physics_playing: bool,
    scene3d_physics_revision: u64,
    scene2d_camera: Option<Entity>,
    scene2d_revision: u64,
    scene_layer_roots: Vec<SpawnedUiLayer>,
    scene_layer_signature: String,
    scene_layer_composed: Option<ComposedScene>,
    scene_layer_revision: u64,
    views: HashMap<DocumentId, DocumentViewState>,
    unsaved_prompt: Option<UnsavedPrompt>,
    ui_roots: Vec<Entity>,
    ui_revision: u64,
    ui_drag: Option<CanvasDrag>,
    ui_pan: Option<UiPoint>,
    outliner_revision: u64,
    outliner_document: Option<DocumentId>,
    outliner_selection: Selection,
    outliner_anchor: Option<String>,
    outliner_map: Vec<String>,
    outliner_filter: String,
    outliner_screen_filter_signature: String,
    outliner_expanded: HashSet<String>,
    outliner_expanded_signature: String,
    inspector_signature: String,
    inspector_kinds: HashMap<String, PropertyKind>,
    color_picker: Option<color_picker::ColorPickerState>,
    viewport_tabs_signature: String,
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
    preview_import_assets: Vec<String>,
    preview_texture_assets: Vec<String>,
    preview_assets_loaded: bool,
    preview_import_index: usize,
    preview_import_assets_signature: String,
    preview_target_size: [String; 3],
    add_shape: SceneShape,
    add_shape_2d: AddShape2DState,
    add_material: PbrMaterialOverride,
    show_object_settings: bool,
    last_viewport_click: Option<(String, Instant)>,
    last_outliner_click: Option<(String, Instant)>,
    project_assets: Arc<ProjectAssetIndex>,
    project_folder: String,
    project_filter: String,
    project_selected: Option<String>,
    project_collapsed: HashSet<String>,
    project_rename: Option<ProjectRenameAction>,
    project_clipboard: Option<ProjectClipboard>,
    project_folders: Vec<AssetFolder>,
    project_grid: Vec<ProjectExplorerItem>,
    project_thumbnails: HashMap<String, ProjectThumbnail>,
    project_animations: HashMap<String, ProjectAnimationCache>,
    project_hovered_model: Option<String>,
    project_hover_started: Option<Instant>,
    project_hover_frame: Option<usize>,
    project_context_menu: Option<ProjectContextMenu>,
    outliner_context_menu: Option<OutlinerContextMenu>,
    project_items_signature: String,
    project_breadcrumbs_signature: String,
    project_picker: Option<ExplorerPicker>,
    project_drag: Option<AssetDrag>,
    last_explorer_click: Option<(String, Instant)>,
    audio_preview: AudioPreviewState,
    transform_tooltip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExplorerPickerTarget {
    ImportModel,
    TextureChannel {
        prefix: &'static str,
        channel: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExplorerPicker {
    target: ExplorerPickerTarget,
    kind: AssetKind,
}

#[derive(Clone, Debug)]
struct AssetDrag {
    path: String,
    kind: AssetKind,
    start: UiPoint,
    active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProjectRenameAction {
    NewFolder { folder: String },
    Rename(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectClipboardMode {
    Cut,
    Copy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProjectClipboard {
    path: String,
    mode: ProjectClipboardMode,
}

#[derive(Clone, Debug)]
struct ProjectThumbnail {
    stamp: String,
    preview: Option<EmbeddedTexturePreview>,
    animation_duration: Option<f32>,
}

#[derive(Clone, Debug)]
struct ProjectAnimationCache {
    stamp: String,
    animation: Option<ModelThumbnailAnimation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProjectContextMenu {
    folder: String,
    target: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OutlinerContextMenu {
    target: Option<String>,
}

struct DetectedDropTarget {
    kind: DropTargetKind,
    channel_context: Option<(&'static str, String)>,
}

#[derive(Clone, Debug)]
struct EditorOutlinerRow {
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

impl Default for EditorAppState {
    fn default() -> Self {
        Self {
            scene_view: SceneViewport::default(),
            scene2d_view: Scene2DViewState::default(),
            scene2d_preview_entities: Vec::new(),
            scene2d_physics_playing: false,
            scene3d_physics_playing: false,
            scene3d_physics_revision: u64::MAX,
            scene2d_camera: None,
            scene2d_revision: u64::MAX,
            scene_layer_roots: Vec::new(),
            scene_layer_signature: String::new(),
            scene_layer_composed: None,
            scene_layer_revision: 0,
            views: HashMap::new(),
            unsaved_prompt: None,
            ui_roots: Vec::new(),
            ui_revision: u64::MAX,
            ui_drag: None,
            ui_pan: None,
            outliner_revision: u64::MAX,
            outliner_document: None,
            outliner_selection: Selection::none(),
            outliner_anchor: None,
            outliner_map: Vec::new(),
            outliner_filter: String::new(),
            outliner_screen_filter_signature: String::new(),
            outliner_expanded: HashSet::new(),
            outliner_expanded_signature: String::new(),
            inspector_signature: String::new(),
            inspector_kinds: HashMap::new(),
            color_picker: None,
            viewport_tabs_signature: String::new(),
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
            preview_import_assets: Vec::new(),
            preview_texture_assets: Vec::new(),
            preview_assets_loaded: false,
            preview_import_index: 0,
            preview_import_assets_signature: String::new(),
            preview_target_size: ["2.0".to_string(), "2.0".to_string(), "2.0".to_string()],
            add_shape: default_add_shape("Cube"),
            add_shape_2d: AddShape2DState::default(),
            add_material: PbrMaterialOverride::default(),
            show_object_settings: false,
            last_viewport_click: None,
            last_outliner_click: None,
            project_assets: Arc::new(ProjectAssetIndex::default()),
            project_folder: String::new(),
            project_filter: String::new(),
            project_selected: None,
            project_collapsed: HashSet::new(),
            project_rename: None,
            project_clipboard: None,
            project_folders: Vec::new(),
            project_grid: Vec::new(),
            project_thumbnails: HashMap::new(),
            project_animations: HashMap::new(),
            project_hovered_model: None,
            project_hover_started: None,
            project_hover_frame: None,
            project_context_menu: None,
            outliner_context_menu: None,
            project_items_signature: String::new(),
            project_breadcrumbs_signature: String::new(),
            project_picker: None,
            project_drag: None,
            last_explorer_click: None,
            audio_preview: AudioPreviewState::default(),
            transform_tooltip: String::new(),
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
        ensure_physics_icon_texture(ecs);
        let start_visible = self.settings.start_visible || editor_mode_requested();
        let managed_2d = ecs.get_resource::<ignit_2d::Scene2DBatch>().is_none();
        if managed_2d {
            ecs.insert_resource(ignit_2d::Scene2DBatch::default());
            ecs.insert_resource(ignit_ecs_bridge::CursorWorld2D::default());
            ecs.insert_resource(EditorManagedScene2D);
        }

        let mut shell = EditorShell::new();
        let mut startup_status = "Empty workspace".to_string();
        if let Some(source) = ecs
            .get_resource::<SceneOverlaySource>()
            .map(|source| source.clone())
        {
            let overlay_path = source.overlay_path().to_string();
            let resolved = resolve_document_path(&overlay_path);
            match load_overlay_document(&source, &resolved) {
                Ok((document, diagnostics)) => {
                    shell.open_document(document, Some(resolved.clone()));
                    for line in diagnostics {
                        shell.push_diagnostic(Diagnostic::warning(line));
                    }
                    startup_status = format!("Editing overlay for {overlay_path}");
                }
                Err(error) => {
                    let message = format!("Could not open scene overlay '{overlay_path}': {error}");
                    notify(
                        ecs,
                        UiNotificationSeverity::Warning,
                        "Overlay load failed",
                        message.clone(),
                        "editor-overlay-load",
                    );
                    shell.push_diagnostic(Diagnostic::warning(message.clone()));
                    startup_status = message;
                }
            }
        } else if let Some(path) = self.settings.initial_document.as_deref() {
            let resolved = resolve_document_path(path);
            match load_document_for_path(&resolved) {
                Ok(document) => {
                    shell.open_document(document, Some(resolved.clone()));
                    startup_status = format!("Opened {resolved}");
                }
                Err(error) => {
                    let message = format!("Could not open {path}: {error}");
                    notify(
                        ecs,
                        UiNotificationSeverity::Warning,
                        "Document load failed",
                        message.clone(),
                        "editor-document-load",
                    );
                    shell.push_diagnostic(Diagnostic::warning(message.clone()));
                    startup_status = message;
                }
            }
        }
        shell.set_project(EditorProject::new(self.settings.title.clone(), "."));
        shell.sync_project_documents();
        if !shell.document_ids().is_empty() {
            shell.push_diagnostic(Diagnostic::info(startup_status.clone()));
        }
        let initial_active = shell.active_id();
        ecs.insert_resource(shell);

        let debug_docked = self.settings.manage_debug_ui && debug_panels_present(ecs);
        if let Some(mut dock) = ecs.get_resource_mut::<UiDockState>() {
            dock.enabled = start_visible;
            dock.floating_viewport = true;
            dock.layout = default_layout();
            dock.host = Some(ROOT.into());
            dock.top_inset = TOPBAR_HEIGHT;
            let layout_path = self
                .settings
                .layout_path
                .as_deref()
                .map(|path| mode_layout_path(path, start_visible));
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

        if let Some(mut dock) = ecs.get_resource_mut::<UiDockState>() {
            dock.set_non_dockable(UiId::from(ADD_SHAPE_WINDOW), true);
            dock.set_non_dockable(UiId::from(ADD_SHAPE_2D_WINDOW), true);
            dock.set_non_dockable(UiId::from(IMPORT_MODEL_WINDOW), true);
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
        color_picker::ensure_wheel_texture(ecs);
        ignit_scene_editor::ensure_editor_marker_resources(ecs);
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(UI_SELECTION_OUTLINE)) {
            let _ = ecs.attach_component(
                &handle.entity,
                UiPaintOrder(UI_SELECTION_OUTLINE_PAINT_ORDER),
            );
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(SCENE_2D_SELECTION_OUTLINE)) {
            let _ = ecs.attach_component(
                &handle.entity,
                UiPaintOrder(UI_SELECTION_OUTLINE_PAINT_ORDER),
            );
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(VIEWPORT_TABS)) {
            let _ = ecs.attach_component(&handle.entity, UiPaintOrder(VIEWPORT_TABS_PAINT_ORDER));
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(TOPBAR)) {
            let _ = ecs.attach_component(&handle.entity, UiPaintOrder(TOPBAR_PAINT_ORDER));
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(PREVIEW_CHANNEL_ZOOM)) {
            let _ = ecs.attach_component(&handle.entity, UiPaintOrder(PREVIEW_ZOOM_PAINT_ORDER));
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(PROJECT_EXPLORER_CONTEXT_MENU)) {
            let _ = ecs.attach_component(&handle.entity, UiPaintOrder(1_540_000_000));
        }
        if let Some(handle) = UiHandle::find(ecs, &UiId::from(ASSET_DRAG_GHOST)) {
            let _ = ecs.attach_component(&handle.entity, UiPaintOrder(1_550_000_000));
        }
        ecs.insert_resource(UiMenuBar::new(MENU_BAR, editor_menus()));

        if debug_docked {
            adopt_debug_panels(ecs);
            install_docked_debug_state(ecs, start_visible);
            sync_docked_panel_flags(ecs);
        }
        close_orphaned_windows(ecs, debug_docked);

        let saved_camera = ecs.get_resource::<ActiveCamera>().map(|active| active.0);
        let saved_camera_aspect = saved_camera.and_then(|camera| camera_aspect(ecs, camera));
        if !start_visible {
            set_node_visible(ecs, ROOT, false);
            set_node_visible(ecs, MOBILE_ROOT, true);
            ecs.insert_resource(UiViewportRect::default());
        }

        let _ = initial_active;
        ecs.insert_resource(EditorAppState {
            status: startup_status,
            visible: start_visible,
            debug_docked,
            saved_camera,
            saved_camera_aspect,
            ..Default::default()
        });
        if start_visible {
            let mut state = ecs
                .get_resource::<EditorAppState>()
                .map(|state| (*state).clone())
                .unwrap_or_default();
            set_editor_visible(ecs, &mut state, true);
            ecs.insert_resource(state);
        }
        let mut systems: Vec<Box<dyn ignit_ecs::System>> = Vec::new();
        if managed_2d {
            systems.push(Box::new(ignit_app::Extract2DSystem::new()));
        }
        systems
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(EditorAppSystem {
            toggle_key: self.settings.toggle_key,
        })]
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn ignit_app::LayerRenderer>>,
    ) {
        ignit_scene_editor::register_scene_gizmo_overlay(ecs, layer_renderers);
        if ecs.get_resource::<EditorManagedScene2D>().is_some() {
            ignit_app::Scene2DModule::new().register_overlays(ecs, layer_renderers);
        }
    }

    fn handle_close_request(&self, ecs: &mut World) -> bool {
        intercept_close_request(ecs)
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
        let mut events: Vec<UiEvent> = world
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
                state.scene_view.hide_transform_gizmo(world);
                hide_marker(world);
                hide_ui_selection_outline(world);
                hide_scene2d_selection_outline(world);
                hide_scene2d_camera_marker(world);
                clear_scene2d_markers(world);
                clear_scene2d_preview(world, &mut state);
                clear_scene2d_overlay_viewport(world);
                hide_scene_layer_2d_outline(world);
                physics_preview::clear_preview_3d(world);
                physics_preview::set_host_paused_3d(world, false);
                set_node_visible(world, PREVIEW_CHANNEL_ZOOM, false);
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

        if !state.preview_assets_loaded {
            refresh_preview_assets(&mut state);
        } else {
            refresh_project_assets_if_stale(&mut state);
        }
        let prompt_open = state.unsaved_prompt.is_some();
        let mut dragging_asset = false;
        if prompt_open {
            release_cursor_for_modal(world);
            if input.key_pressed(UiKey::Escape) {
                cancel_unsaved_prompt(world, &mut state);
            }
        } else {
            update_project_context_menu(world, &mut state, &input);
            update_outliner_context_menu(world, &mut state, &input);
            handle_explorer_press(&mut state, &events, &input);
            dragging_asset = state.project_drag.as_ref().is_some_and(|drag| drag.active);
            if dragging_asset {
                events.retain(|event| !matches!(event, UiEvent::Click { .. }));
            }
            handle_shortcuts(world, &mut state, &input);
            ignit_ui::menu::update(world);
            if input.key_pressed(UiKey::Escape)
                && !state.scene_view.is_flying()
                && !state.scene_view.is_transforming()
            {
                let modal_open = [HELP_SHORTCUTS, HELP_ABOUT].iter().any(|id| {
                    ui_entity(world, id).is_some_and(|entity| {
                        world
                            .get_component_store::<UiStyle>()
                            .and_then(|store| {
                                store
                                    .get_component(entity.index)
                                    .map(|style| style.visible == Some(true))
                            })
                            .unwrap_or(false)
                    })
                });
                set_modal_visible(world, HELP_SHORTCUTS, false);
                set_modal_visible(world, HELP_ABOUT, false);
                if state.project_context_menu.is_some() {
                    close_project_context_menu(world, &mut state);
                } else if state.outliner_context_menu.is_some() {
                    close_outliner_context_menu(world, &mut state);
                } else if state.project_rename.is_some() {
                    cancel_project_rename(world, &mut state);
                    state.status = "Rename cancelled".to_string();
                } else if state.project_picker.is_some() {
                    state.project_picker = None;
                    state.status = "Picker cancelled".to_string();
                } else if !modal_open && has_any_selection(world, &state) {
                    deselect_all(world, &mut state);
                }
            }
        }
        handle_events_with_modifiers(world, &mut state, &events, input.modifiers);
        let prompt_active = prompt_open || state.unsaved_prompt.is_some();
        if !prompt_active {
            color_picker::update_pointer(
                world,
                &mut state.color_picker,
                COLOR_PICKER_PREFIX,
                INSPECTOR_PREFIX,
                &input,
            );
        }
        let interacting = state.ui_drag.is_some() || state.ui_pan.is_some();
        if !dragging_asset && !prompt_active {
            handle_viewport(world, &mut state, &input);
        }
        sync_center(world, &mut state);
        let host_physics_paused = !(active_document_mode(world)
            == Some(EditorDocumentMode::Scene3d)
            && state.scene3d_physics_playing);
        physics_preview::set_host_paused_3d(world, host_physics_paused);
        let dt = world
            .get_resource::<DeltaTime>()
            .map(|delta| delta.0 as f32)
            .unwrap_or(1.0 / 60.0);
        match active_document_mode(world) {
            Some(EditorDocumentMode::Scene2d) => {
                physics_preview::step_preview(world, state.scene2d_physics_playing, dt);
            }
            Some(EditorDocumentMode::Scene3d) => {
                physics_preview::step_preview_3d(
                    world,
                    &mut state.scene_view,
                    state.scene3d_physics_playing,
                    dt,
                );
            }
            _ => {}
        }
        sync_model_preview(world, &mut state);
        sync_import_model_panel(world, &mut state);
        update_preview_channel_zoom(world);
        update_isolate_button(world, &state);
        update_asset_drag(world, &mut state, &input);
        rebuild_outliner(world, &mut state);
        rebuild_project_explorer(world, &mut state);
        update_project_thumbnail_hover(world, &mut state, &input);
        rebuild_inspector(world, &mut state);
        rebuild_viewport_tabs(world, &mut state);
        update_toolbar(world, &state);
        update_transform_tooltip(world, &mut state);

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
    const FUNCTIONS: [u8; 7] = [2, 3, 4, 5, 6, 7, 10];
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
fn debug_panel_id(index: usize) -> Option<ignit_debug_ui::state::PanelId> {
    use ignit_debug_ui::state::PanelId;

    match index {
        0 => Some(PanelId::Performance),
        1 => Some(PanelId::Console),
        2 => Some(PanelId::Rendering),
        3 => Some(PanelId::Animation),
        4 => Some(PanelId::Ecs),
        5 => Some(PanelId::Pipeline),
        6 => Some(PanelId::Audio),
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

fn resolve_document_path(path: &str) -> String {
    if Path::new(path).is_file() {
        return path.to_string();
    }
    let asset_path = Path::new("Assets").join(path);
    if asset_path.is_file() {
        return asset_path.to_string_lossy().into_owned();
    }
    path.to_string()
}

fn load_document_from_path(path: &str) -> Result<Box<dyn EditorDocument>, String> {
    let resolved = resolve_document_path(path);
    let document = SceneDocument::load(&resolved)
        .map_err(|error| format!("scene document '{path}': {error}"))?;
    match document.kind() {
        SceneKind::Ui => {
            let mut editor = UiEditorDocument::from_scene_document(document)?;
            editor.set_path(&resolved);
            Ok(Box::new(editor))
        }
        SceneKind::Scene3D => {
            let mut editor = SceneEditorDocument::from_scene_document(document)?;
            editor.set_path(&resolved);
            Ok(Box::new(editor))
        }
        SceneKind::Scene2D => {
            let mut editor = Scene2DEditorDocument::from_document(document)?;
            editor.set_path(&resolved);
            Ok(Box::new(editor))
        }
    }
}

fn load_overlay_document(
    source: &SceneOverlaySource,
    effective_path: &str,
) -> Result<(Box<dyn EditorDocument>, Vec<String>), String> {
    let applied = source.resolve().map_err(|error| error.to_string())?;
    let base = source.base().clone();
    let document: Box<dyn EditorDocument> = match applied.document.kind() {
        SceneKind::Scene3D => {
            let mut editor = SceneEditorDocument::from_overlay(base, applied.document)?;
            editor.set_path(effective_path);
            Box::new(editor)
        }
        SceneKind::Scene2D => {
            let mut editor = Scene2DEditorDocument::from_overlay(base, applied.document)?;
            editor.set_path(effective_path);
            Box::new(editor)
        }
        SceneKind::Ui => {
            return Err("UI scenes do not support code-scene overlays".to_string());
        }
    };
    Ok((document, applied.diagnostics))
}

fn load_document_for_path(path: &str) -> Result<Box<dyn EditorDocument>, String> {
    match load_document_from_path(path) {
        Ok(document) => Ok(document),
        Err(error) => {
            // A project-relative `Assets/...` path can be supplied while the
            // process working directory already points at an `Assets/` root.
            // Retry through the logical asset path before reporting failure.
            if let Some(logical) = path.replace('\\', "/").strip_prefix("Assets/")
                && let Ok(document) = load_document_from_path(logical)
            {
                return Ok(document);
            }
            Err(error)
        }
    }
}

fn editor_window_ids(debug_docked: bool) -> HashSet<UiId> {
    let mut keep: HashSet<UiId> = [
        UiId::from(OUTLINER),
        UiId::from(PROJECT_EXPLORER),
        UiId::from(MODEL_PREVIEW),
    ]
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
        UiDockAxis::Vertical,
        0.72,
        UiDockNode::split_with(
            UiDockAxis::Horizontal,
            0.32,
            UiDockNode::tabs([OUTLINER]),
            UiDockNode::viewport(),
        ),
        UiDockNode::tabs([PROJECT_EXPLORER]),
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
                UiMenuItem::action("Add Group", "editor.add_group"),
                UiMenuItem::action("Add 2D Camera", "scene.add_2d_camera"),
                UiMenuItem::action("Add 2D Physics", "scene.add_2d_physics"),
                UiMenuItem::action("Enable Physics Preview", "scene.physics.toggle"),
                UiMenuItem::submenu(
                    "2D Physics Preview",
                    vec![
                        UiMenuItem::action("Play", "scene.physics2d.play"),
                        UiMenuItem::action("Pause", "scene.physics2d.pause"),
                        UiMenuItem::action("Reset", "scene.physics2d.reset"),
                        UiMenuItem::action("Step", "scene.physics2d.step"),
                    ],
                ),
                UiMenuItem::action("Reload Layers", "scene.reload_layers"),
                UiMenuItem::action("Add Shape…", "scene.add_shape"),
                UiMenuItem::action("Import Model…", "scene.import_model"),
                UiMenuItem::action("Focus Selection", "editor.focus").shortcut("F"),
                UiMenuItem::action("Isolate Selection", "scene.isolate").shortcut("P"),
                UiMenuItem::action("Move Tool", "scene.tool.move").shortcut("1"),
                UiMenuItem::action("Rotate Tool", "scene.tool.rotate").shortcut("2"),
                UiMenuItem::action("Scale Tool", "scene.tool.scale").shortcut("3"),
                UiMenuItem::submenu(
                    "Transform Orientation",
                    vec![
                        UiMenuItem::action("World", "scene.orientation.world").shortcut("4"),
                        UiMenuItem::action("Local", "scene.orientation.local").shortcut("5"),
                        UiMenuItem::action("View", "scene.orientation.view").shortcut("6"),
                    ],
                ),
            ],
        },
        UiMenu {
            title: "View".to_string(),
            items: vec![
                UiMenuItem::action("Viewport", "view.viewport"),
                UiMenuItem::action("Float Viewport", "view.viewport_float"),
                UiMenuItem::action("Reset Layout", "view.reset_layout"),
                UiMenuItem::action("Scene Panel", "view.outliner"),
                UiMenuItem::action("Project Explorer", "view.project_explorer"),
                UiMenuItem::action("Model Preview", "view.model_preview"),
                UiMenuItem::action("Free-flight Camera", "view.fly").shortcut("G"),
                UiMenuItem::action("Scene Camera", "view.scene2d_camera").shortcut("C"),
                UiMenuItem::submenu(
                    "Debug Panels",
                    vec![
                        UiMenuItem::action("Performance", "view.performance").shortcut("F2"),
                        UiMenuItem::action("Console", "view.console").shortcut("F3"),
                        UiMenuItem::action("Rendering", "view.rendering").shortcut("F4"),
                        UiMenuItem::action("Animation", "view.animation").shortcut("F5"),
                        UiMenuItem::action("ECS", "view.ecs").shortcut("F6"),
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

fn build_unsaved_dialog() -> UiDocumentNode {
    UiDocumentNode::new(UNSAVED_DIALOG)
        .layout(
            UiLayout::column()
                .absolute()
                .size(460.0, 190.0)
                .padding(18.0)
                .gap(12.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Modal { open: false })
        .style(UiStyle::default().class("panel").visible(false))
        .child(
            UiDocumentNode::new(format!("{UNSAVED_DIALOG}_title"))
                .text("Unsaved changes")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 18.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new(UNSAVED_MESSAGE)
                .text("")
                .layout(UiLayout::column().width_full().grow().shrink(1.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 13.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new(format!("{UNSAVED_DIALOG}_actions"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(32.0)
                        .gap(8.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::button(UNSAVED_CANCEL, "Cancel"))
                .child(chrome::button(UNSAVED_DISCARD, "Discard"))
                .child(chrome::button(UNSAVED_SAVE, "Save")),
        )
}

fn toolbar_symbol_button(id: &str, symbol: &str) -> UiDocumentNode {
    toolbar_symbol_button_sized(id, symbol, 17.0, None)
}

fn toolbar_symbol_button_sized(
    id: &str,
    symbol: &str,
    size: f32,
    line_height: Option<f32>,
) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .size(36.0, 28.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: symbol.to_string(),
        })
        .focusable()
        .style(UiStyle::default().class("panel").radius(4.0))
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .text(symbol)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size,
                    line_height,
                    weight: 600,
                    center_glyphs: true,
                    ..Default::default()
                })),
        )
}

fn toolbar_icon_button(id: &str, texture: &str, label: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .size(36.0, 28.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: label.to_string(),
        })
        .focusable()
        .style(UiStyle::default().class("panel").radius(4.0))
        .child(
            UiDocumentNode::new(format!("{id}_icon"))
                .layout(UiLayout::default().size(20.0, 20.0).shrink(0.0))
                .style(UiStyle::default().image(UiImageStyle::default()))
                .image(UiImage::new(texture)),
        )
}

fn ensure_physics_icon_texture(world: &mut World) {
    if let Some(mut textures) = world.get_resource_mut::<UiEmbeddedTextures>() {
        if !textures.0.contains_key(PHYSICS_ICON_TEXTURE_KEY) {
            textures
                .0
                .insert(PHYSICS_ICON_TEXTURE_KEY.to_string(), physics_icon_texture());
        }
        return;
    }
    let mut textures = std::collections::HashMap::new();
    textures.insert(PHYSICS_ICON_TEXTURE_KEY.to_string(), physics_icon_texture());
    world.insert_resource(UiEmbeddedTextures(textures));
}

fn physics_icon_texture() -> UiEmbeddedTexture {
    const SIZE: u32 = 48;
    const ORBITS: [(f32, f32, f32); 3] = [
        (18.0, 7.2, 0.0),
        (18.0, 7.2, std::f32::consts::FRAC_PI_3),
        (18.0, 7.2, -std::f32::consts::FRAC_PI_3),
    ];
    let center = SIZE as f32 * 0.5;
    let curves: Vec<Vec<(f32, f32)>> = ORBITS
        .into_iter()
        .map(|(major, minor, angle)| {
            let (sin_a, cos_a) = angle.sin_cos();
            (0..=96)
                .map(|index| {
                    let t = index as f32 / 96.0 * std::f32::consts::TAU;
                    let x = major * t.cos();
                    let y = minor * t.sin();
                    (
                        center + x * cos_a - y * sin_a,
                        center + x * sin_a + y * cos_a,
                    )
                })
                .collect()
        })
        .collect();
    let segment_distance = |px: f32, py: f32, a: (f32, f32), b: (f32, f32)| {
        let vx = b.0 - a.0;
        let vy = b.1 - a.1;
        let length_sq = vx * vx + vy * vy;
        let t = if length_sq <= f32::EPSILON {
            0.0
        } else {
            (((px - a.0) * vx + (py - a.1) * vy) / length_sq).clamp(0.0, 1.0)
        };
        let dx = px - (a.0 + vx * t);
        let dy = py - (a.1 + vy * t);
        (dx * dx + dy * dy).sqrt()
    };
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let mut orbit_distance = f32::INFINITY;
            for curve in &curves {
                for pair in curve.windows(2) {
                    orbit_distance = orbit_distance.min(segment_distance(px, py, pair[0], pair[1]));
                }
            }
            let orbit_alpha = (2.3 - orbit_distance).clamp(0.0, 1.0);
            let nucleus_distance = ((px - center).powi(2) + (py - center).powi(2)).sqrt();
            let nucleus_alpha = (4.8 - nucleus_distance).clamp(0.0, 1.0);
            let alpha = orbit_alpha.max(nucleus_alpha);
            pixels.extend_from_slice(&[255, 255, 255, (alpha * 255.0).round() as u8]);
        }
    }
    UiEmbeddedTexture {
        width: SIZE,
        height: SIZE,
        pixels,
    }
}

fn build_root(view_width: f32, view_height: f32) -> UiDocumentNode {
    let viewport_tabs = UiDocumentNode::new(VIEWPORT_TABS)
        .layout(
            UiLayout::row()
                .absolute()
                .size(720.0, VIEWPORT_TAB_HEIGHT)
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(6.0),
                    right: UiLengthPercentage::Length(6.0),
                    top: UiLengthPercentage::Length(2.0),
                    bottom: UiLengthPercentage::Length(2.0),
                })
                .gap(3.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(6.0).visible(false));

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
                .layout(UiLayout {
                    min_height: UiDimension::Length(0.0),
                    ..UiLayout::column().height_full().grow().gap(2.0).shrink(1.0)
                })
                .child(
                    UiDocumentNode::new("editor_app_scene_search_row")
                        .layout(
                            UiLayout::row()
                                .width_full()
                                .height(28.0)
                                .align_items(ignit_ui::UiAlign::Center)
                                .shrink(0.0),
                        )
                        .child(search_box_with_clear(
                            SCENE_SEARCH,
                            SCENE_SEARCH_CLEAR,
                            "Type to search scene…",
                        )),
                )
                .child(
                    UiDocumentNode::new(OUTLINER_ACTIONS)
                        .layout(
                            UiLayout::row()
                                .width_full()
                                .height(28.0)
                                .gap(4.0)
                                .align_items(ignit_ui::UiAlign::Center)
                                .shrink(0.0),
                        )
                        .child(chrome::button(OUTLINER_ADD_BUTTON, "Add"))
                        .child(chrome::button(OUTLINER_GROUP_BUTTON, "Add Group"))
                        .child(chrome::button(OUTLINER_IMPORT_BUTTON, "Import Model"))
                        .child(chrome::button("editor_app_open_model_preview", "Preview"))
                        .child(project_compact_button(GLOBAL_SAVE_BUTTON, "Save"))
                        .child(project_compact_button(GLOBAL_CLOSE_BUTTON, "Close")),
                )
                .child(
                    UiDocumentNode::new(OUTLINER_OUTER_SCROLL)
                        .layout(UiLayout {
                            flex_grow: 1.0,
                            flex_shrink: 1.0,
                            min_height: UiDimension::Length(0.0),
                            ..UiLayout::column().width_full()
                        })
                        .scroll()
                        .child(outliner_children),
                ),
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

    let outline_style = UiStyle {
        visible: Some(false),
        border: Some(ignit_ui::UiBorder {
            width: 2.0,
            color: UiColor::token("accent"),
        }),
        ..Default::default()
    };
    let outline_layout = UiLayout::default()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(0.0),
            right: UiDimension::Auto,
            top: UiDimension::Length(0.0),
            bottom: UiDimension::Auto,
        })
        .size(0.0, 0.0);
    let ui_outline = UiDocumentNode::new(UI_SELECTION_OUTLINE)
        .layout(outline_layout.clone())
        .style(outline_style.clone());
    let scene_2d_outline = UiDocumentNode::new(SCENE_2D_SELECTION_OUTLINE)
        .layout(outline_layout)
        .style(outline_style);
    let scene_2d_camera_marker = UiDocumentNode::new(SCENE_2D_CAMERA_MARKER)
        .layout(UiLayout::default().absolute().size(14.0, 14.0))
        .style(UiStyle {
            visible: Some(false),
            border: Some(ignit_ui::UiBorder {
                width: 2.0,
                color: UiColor::Rgba([1.0, 0.72, 0.22, 1.0]),
            }),
            ..Default::default()
        });
    let scene_layer_2d_outline = UiDocumentNode::new(SCENE_LAYER_2D_OUTLINE)
        .layout(UiLayout::default().absolute().size(0.0, 0.0))
        .style(UiStyle {
            visible: Some(false),
            border: Some(ignit_ui::UiBorder {
                width: 2.0,
                color: UiColor::token("accent"),
            }),
            ..Default::default()
        });

    let transform_toolbar = UiDocumentNode::new(TRANSFORM_TOOLBAR)
        .layout(
            UiLayout::row()
                .absolute()
                .size(TRANSFORM_TOOLBAR_WIDTH, 36.0)
                .padding(4.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(
            UiDocumentNode::new("editor_app_tool_group")
                .layout(
                    UiLayout::row()
                        .height(28.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(toolbar_symbol_button("editor_app_tool_move", "↔"))
                .child(toolbar_symbol_button("editor_app_tool_rotate", "↻"))
                .child(toolbar_symbol_button("editor_app_tool_scale", "↗")),
        );
    let orientation_toolbar = UiDocumentNode::new(ORIENTATION_TOOLBAR)
        .layout(
            UiLayout::row()
                .absolute()
                .size(ORIENTATION_TOOLBAR_WIDTH, 36.0)
                .padding(4.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(
            UiDocumentNode::new("editor_app_orientation_group")
                .layout(
                    UiLayout::row()
                        .height(28.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(toolbar_symbol_button_sized(
                    &format!("{ORIENTATION_BUTTON_PREFIX}world"),
                    "⊕",
                    13.0,
                    Some(22.0),
                ))
                .child(toolbar_symbol_button(
                    &format!("{ORIENTATION_BUTTON_PREFIX}local"),
                    "❖",
                ))
                .child(toolbar_symbol_button(
                    &format!("{ORIENTATION_BUTTON_PREFIX}view"),
                    "○",
                )),
        );
    let physics_toolbar = UiDocumentNode::new(PHYSICS_TOOLBAR)
        .layout(
            UiLayout::row()
                .absolute()
                .size(PHYSICS_TOOLBAR_WIDTH, 36.0)
                .padding(4.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(toolbar_icon_button(
            PHYSICS_TOGGLE,
            PHYSICS_ICON_TEXTURE_KEY,
            "Physics preview",
        ));
    let transform_tooltip = UiDocumentNode::new(TRANSFORM_TOOLTIP)
        .layout(
            UiLayout::default()
                .absolute()
                .size(300.0, 54.0)
                .padding(8.0)
                .shrink(0.0),
        )
        .text("")
        .style(
            UiStyle::default()
                .class("panel")
                .radius(6.0)
                .visible(false)
                .padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    ..Default::default()
                }),
        );
    let transform_hud = UiDocumentNode::new(TRANSFORM_HUD)
        .layout(
            UiLayout::row()
                .absolute()
                .size(340.0, 30.0)
                .padding(6.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .text("")
        .style(
            UiStyle::default()
                .background(UiColor::Rgba([0.05, 0.06, 0.08, 0.86]))
                .radius(6.0)
                .visible(false)
                .padding_text(UiTextStyle {
                    size: 15.0,
                    weight: 600,
                    color: UiColor::Rgba([1.0, 1.0, 1.0, 1.0]),
                    ..Default::default()
                }),
        );

    let object_settings = UiDocumentNode::new(OBJECT_SETTINGS)
        .layout(
            UiLayout::column()
                .absolute()
                .size(372.0, 300.0)
                .padding(8.0)
                .gap(4.0)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(8.0).visible(false))
        .child(
            UiDocumentNode::new("editor_app_object_settings_header")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(24.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new(OBJECT_SETTINGS_TITLE)
                        .text("Object Settings")
                        .layout(UiLayout::default().grow().shrink(1.0))
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            weight: 600,
                            ..Default::default()
                        })),
                )
                .child(
                    UiDocumentNode::new(OBJECT_SETTINGS_DESELECT_BUTTON)
                        .layout(
                            UiLayout::row()
                                .size(20.0, 20.0)
                                .justify(ignit_ui::UiJustify::Center)
                                .align_items(ignit_ui::UiAlign::Center)
                                .shrink(0.0),
                        )
                        .focusable()
                        .style(UiStyle::default().class("panel").radius(4.0))
                        .child(
                            UiDocumentNode::new(format!("{OBJECT_SETTINGS_DESELECT_BUTTON}_label"))
                                .text("×")
                                .style(UiStyle::default().padding_text(UiTextStyle {
                                    size: 12.0,
                                    wrap: ignit_ui::UiTextWrap::NoWrap,
                                    ..Default::default()
                                })),
                        ),
                ),
        )
        .child(
            UiDocumentNode::new(OBJECT_SETTINGS_SCROLL)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_height: UiDimension::Length(0.0),
                    ..UiLayout::column().width_full()
                })
                .scroll()
                .child(
                    UiDocumentNode::new(OBJECT_SETTINGS_LIST)
                        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0)),
                ),
        );

    let topbar = build_editor_topbar();
    let mut root = UiDocumentNode::new(ROOT)
        .layout(UiLayout::row().width_full().height_full())
        .style(UiStyle::default())
        .child(marker)
        .child(ui_outline)
        .child(transform_toolbar)
        .child(orientation_toolbar)
        .child(physics_toolbar)
        .child(transform_tooltip)
        .child(transform_hud)
        .child(object_settings)
        .child(topbar)
        .child(scene_2d_outline)
        .child(scene_2d_camera_marker)
        .child(scene_layer_2d_outline)
        .child(viewport_tabs)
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
                    UiDocumentNode::new(OUTLINER_FRAME)
                        .layout(
                            UiLayout::column()
                                .width_full()
                                .height_full()
                                .padding_edges(UiEdges {
                                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                                    top: ignit_ui::UiLengthPercentage::Length(4.0),
                                    bottom: ignit_ui::UiLengthPercentage::Length(8.0),
                                })
                                .gap(4.0),
                        )
                        .child(outliner_body),
                ),
        )
        .child(build_project_explorer_panel())
        .child(project_context_menu_node())
        .child(outliner_context_menu_node())
        .child(chrome::panel(
            MODEL_PREVIEW,
            "Model Preview",
            MODEL_PREVIEW_CONTENT,
            build_model_preview_content(),
            700.0,
            780.0,
        ))
        .child(asset_drag_ghost_node())
        .child(build_add_shape_panel())
        .child(build_add_shape_2d_panel())
        .child(build_import_model_panel())
        .child(help_dialog(
            HELP_SHORTCUTS,
            "Keyboard shortcuts",
            &[
                ("F1", "Show or hide the editor"),
                (
                    "F2 – F7, F10",
                    "Toggle the Performance, Console, Rendering, Animation, ECS, Pipeline and Audio panels",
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
                (
                    "P",
                    "Isolate the selected object by hiding all other scene objects; press P again or Show All to restore them",
                ),
                (
                    "1 / 2 / 3",
                    "Select the Move, Rotate, or Scale transform tool",
                ),
                (
                    "4 / 5 / 6",
                    "Switch the transform orientation between World, Local, and View",
                ),
                (
                    "2D: 1 / 2 / 3, 4 / 5",
                    "Select the 2D Move, Rotate, or Scale tool and World or Local orientation",
                ),
                (
                    "2D: G / R / S",
                    "Grab, rotate, or scale the selected 2D objects; X/Y constrains an axis, type a number or use arrow keys, then Enter",
                ),
                (
                    "C",
                    "Toggle the 2D Scene Camera / Editor Camera preview when the scene has a camera",
                ),
                ("D", "Deselect the current object or asset (Esc also clears it)"),
                (
                    "Shift+drag / middle-drag",
                    "Pan the orbit camera regardless of scene geometry",
                ),
                ("Alt+drag / right-drag", "Orbit the orbit camera"),
                (
                    "G / R / S",
                    "Grab, rotate, or scale the selected object; press X/Y/Z for an axis, Shift+X/Y/Z for a plane, nudge with arrow keys (Shift for larger steps), type a number, then Enter",
                ),
                (
                    "G (nothing selected)",
                    "Toggle the free-flight scene camera (WASD/QE, Shift boost)",
                ),
                ("Esc", "Cancel a transform, leave free-flight, close menus and dialogs, or deselect the current object"),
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
        ))
        .child(build_project_rename_dialog())
        .child(build_unsaved_dialog())
        .child(preview_channel_zoom_node())
        .child(color_picker::panel(COLOR_PICKER_PREFIX, [1.0; 4]));
    root.view = Some(UiView {
        size: UiSize::new(view_width.max(1.0), view_height.max(1.0)),
        order: 10,
        ..Default::default()
    });
    root
}

fn preview_channel_zoom_node() -> UiDocumentNode {
    UiDocumentNode::new(PREVIEW_CHANNEL_ZOOM)
        .layout(
            UiLayout::default()
                .absolute()
                .size(PREVIEW_CHANNEL_ZOOM_SIZE, PREVIEW_CHANNEL_ZOOM_SIZE)
                .shrink(0.0),
        )
        .style(
            UiStyle::default()
                .class("panel")
                .radius(6.0)
                .visible(false)
                .image(UiImageStyle::default()),
        )
        .image(UiImage::new(""))
}

fn project_compact_button(id: &str, label: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::default()
                .height(28.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(6.0),
                    right: ignit_ui::UiLengthPercentage::Length(6.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: label.to_string(),
        })
        .focusable()
        .style(UiStyle::default().class("panel").radius(4.0))
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .text(label)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        )
}

fn search_box_with_clear(field_id: &str, clear_id: &str, placeholder: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("{field_id}_box"))
        .layout(
            UiLayout::row()
                .grow()
                .shrink(1.0)
                .height(28.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(6.0),
                    right: ignit_ui::UiLengthPercentage::Length(2.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .gap(2.0)
                .align_items(ignit_ui::UiAlign::Center),
        )
        .style(UiStyle::default().class("panel").radius(4.0))
        .child(
            UiDocumentNode::new(field_id)
                .layout(UiLayout {
                    flex_grow: 1.0,
                    min_width: UiDimension::Length(0.0),
                    height: UiDimension::Length(24.0),
                    ..Default::default()
                })
                .widget(ignit_ui::UiWidgetSpec::TextBox {
                    value: String::new(),
                    placeholder: placeholder.to_string(),
                    multiline: false,
                    numeric: false,
                    drag_step: None,
                    drag_min: None,
                    drag_max: None,
                    drag_integer: false,
                    read_only: false,
                })
                .focusable()
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        )
        .child(
            UiDocumentNode::new(clear_id)
                .layout(
                    UiLayout::row()
                        .size(20.0, 20.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .focusable()
                .style(UiStyle::default().radius(3.0))
                .child(
                    UiDocumentNode::new(format!("{clear_id}_label"))
                        .text("×")
                        .style(UiStyle::default().padding_text(UiTextStyle {
                            size: 13.0,
                            wrap: ignit_ui::UiTextWrap::NoWrap,
                            color: UiColor::token("text_muted"),
                            ..Default::default()
                        })),
                ),
        )
}

fn project_rename_field() -> UiDocumentNode {
    UiDocumentNode::new(PROJECT_EXPLORER_RENAME_INPUT)
        .layout(
            UiLayout::default()
                .width_full()
                .height(24.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(6.0),
                    right: ignit_ui::UiLengthPercentage::Length(6.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                }),
        )
        .widget(ignit_ui::UiWidgetSpec::TextBox {
            value: String::new(),
            placeholder: "Name".into(),
            multiline: false,
            numeric: false,
            drag_step: None,
            drag_min: None,
            drag_max: None,
            drag_integer: false,
            read_only: false,
        })
        .focusable()
        .style(UiStyle::default().class("panel").padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            ..Default::default()
        }))
}

fn build_project_rename_dialog() -> UiDocumentNode {
    UiDocumentNode::new(PROJECT_EXPLORER_RENAME_DIALOG)
        .layout(
            UiLayout::column()
                .absolute()
                .size(380.0, 150.0)
                .padding(16.0)
                .gap(10.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Modal { open: false })
        .style(UiStyle::default().class("panel").visible(false))
        .child(
            UiDocumentNode::new(PROJECT_EXPLORER_RENAME_LABEL)
                .text("New Folder")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 16.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(project_rename_field())
        .child(
            UiDocumentNode::new("editor_app_project_rename_actions")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(28.0)
                        .gap(8.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(project_compact_button(
                    PROJECT_EXPLORER_RENAME_CANCEL,
                    "Cancel",
                ))
                .child(project_compact_button(
                    PROJECT_EXPLORER_RENAME_CONFIRM,
                    "OK",
                )),
        )
}

fn build_editor_topbar() -> UiDocumentNode {
    UiDocumentNode::new(TOPBAR)
        .layout(
            UiLayout::row()
                .width_full()
                .height(TOPBAR_HEIGHT)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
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
        .child(
            UiDocumentNode::new(STATUS)
                .text("Ready")
                .layout(
                    UiLayout::row()
                        .grow()
                        .height(24.0)
                        .justify(ignit_ui::UiJustify::End)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(1.0),
                )
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ellipsis: true,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
}

fn build_project_explorer_panel() -> UiDocumentNode {
    let search = UiDocumentNode::new("editor_app_project_search_row")
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(search_box_with_clear(
            PROJECT_EXPLORER_SEARCH,
            PROJECT_EXPLORER_SEARCH_CLEAR,
            "Type to search assets…",
        ));
    let toolbar = UiDocumentNode::new("editor_app_project_toolbar")
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .gap(0.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(
            UiDocumentNode::new("editor_app_project_toolbar_left")
                .layout(
                    UiLayout::row()
                        .width(160.0)
                        .height(28.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(project_compact_button(PROJECT_EXPLORER_REFRESH, "Refresh")),
        )
        .child(
            UiDocumentNode::new("editor_app_project_toolbar_gap")
                .layout(UiLayout::default().width(8.0).height(28.0).shrink(0.0)),
        )
        .child(
            UiDocumentNode::new(PROJECT_EXPLORER_BREADCRUMBS).layout(
                UiLayout::row()
                    .grow()
                    .shrink(1.0)
                    .height(28.0)
                    .gap(2.0)
                    .align_items(ignit_ui::UiAlign::Center)
                    .justify(ignit_ui::UiJustify::Start),
            ),
        );
    let picker_bar = UiDocumentNode::new(PROJECT_EXPLORER_PICKER_BAR)
        .layout(
            UiLayout::row()
                .width_full()
                .height(26.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(6.0),
                    right: ignit_ui::UiLengthPercentage::Length(4.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(UiStyle::default().class("panel").radius(4.0).visible(false))
        .child(
            UiDocumentNode::new(PROJECT_EXPLORER_PICKER_LABEL)
                .text("Pick an asset")
                .layout(UiLayout::default().grow().shrink(1.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        )
        .child(project_compact_button(
            PROJECT_EXPLORER_PICKER_CANCEL,
            "Cancel",
        ));
    let tree = UiDocumentNode::new(PROJECT_EXPLORER_TREE)
        .layout(UiLayout::column().width_full().gap(1.0).shrink(0.0));
    let tree_scroll = UiDocumentNode::new(PROJECT_EXPLORER_TREE_SCROLL)
        .layout(UiLayout {
            min_height: UiDimension::Length(0.0),
            ..UiLayout::column().width(160.0).height_full().shrink(0.0)
        })
        .scroll()
        .child(tree);
    let grid = UiDocumentNode::new(PROJECT_EXPLORER_GRID).layout(UiLayout {
        wrap: ignit_ui::UiFlexWrap::Wrap,
        ..UiLayout::row()
            .width_full()
            .gap(6.0)
            .align_items(ignit_ui::UiAlign::Start)
            .shrink(0.0)
    });
    let grid_scroll = UiDocumentNode::new(PROJECT_EXPLORER_GRID_SCROLL)
        .layout(UiLayout {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            min_width: UiDimension::Length(0.0),
            min_height: UiDimension::Length(0.0),
            ..UiLayout::column().height_full()
        })
        .scroll()
        .child(grid);
    let split = UiDocumentNode::new(PROJECT_EXPLORER_SCROLL)
        .layout(UiLayout {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            min_height: UiDimension::Length(0.0),
            gap: ignit_ui::UiGap {
                width: ignit_ui::UiLengthPercentage::Length(8.0),
                height: ignit_ui::UiLengthPercentage::Length(6.0),
            },
            ..UiLayout::row().width_full()
        })
        .child(tree_scroll)
        .child(grid_scroll);
    let frame = UiDocumentNode::new(PROJECT_EXPLORER_FRAME)
        .layout(
            UiLayout::column()
                .width_full()
                .height_full()
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                    top: ignit_ui::UiLengthPercentage::Length(4.0),
                    bottom: ignit_ui::UiLengthPercentage::Length(8.0),
                })
                .gap(4.0),
        )
        .child(search)
        .child(toolbar)
        .child(picker_bar)
        .child(split)
        .child(
            UiDocumentNode::new(PROJECT_EXPLORER_STATUS)
                .text("0 asset(s)")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(20.0)
                        .padding_edges(UiEdges {
                            left: ignit_ui::UiLengthPercentage::Length(4.0),
                            right: ignit_ui::UiLengthPercentage::Length(4.0),
                            top: ignit_ui::UiLengthPercentage::Zero,
                            bottom: ignit_ui::UiLengthPercentage::Zero,
                        })
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ellipsis: true,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        );
    UiDocumentNode::new(PROJECT_EXPLORER)
        .layout(
            UiLayout::default()
                .width(720.0)
                .height(280.0)
                .absolute()
                .inset(UiEdges {
                    left: UiDimension::Length(0.0),
                    right: UiDimension::Auto,
                    top: UiDimension::Length(0.0),
                    bottom: UiDimension::Auto,
                }),
        )
        .widget(ignit_ui::UiWidgetSpec::FloatingWindow {
            title: "Project Explorer".to_string(),
            open: true,
        })
        .style(UiStyle::default().class("panel"))
        .child(frame)
}

fn asset_drag_ghost_node() -> UiDocumentNode {
    UiDocumentNode::new(ASSET_DRAG_GHOST)
        .layout(
            UiLayout::default()
                .absolute()
                .size(260.0, 26.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .style(
            UiStyle::default()
                .class("panel")
                .radius(4.0)
                .visible(false)
                .padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ellipsis: true,
                    ..Default::default()
                }),
        )
        .text("")
}

fn project_context_menu_node() -> UiDocumentNode {
    UiDocumentNode::new(PROJECT_EXPLORER_CONTEXT_MENU)
        .layout(
            UiLayout::column()
                .absolute()
                .size(
                    PROJECT_EXPLORER_CONTEXT_MIN_WIDTH,
                    PROJECT_EXPLORER_CONTEXT_PADDING * 2.0 + PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT,
                )
                .padding(PROJECT_EXPLORER_CONTEXT_PADDING)
                .gap(PROJECT_EXPLORER_CONTEXT_GAP)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Popup { open: true })
        .style(UiStyle::default().class("panel").radius(6.0).visible(false))
}

fn outliner_context_menu_node() -> UiDocumentNode {
    UiDocumentNode::new(OUTLINER_CONTEXT_MENU)
        .layout(
            UiLayout::column()
                .absolute()
                .size(
                    OUTLINER_CONTEXT_MIN_WIDTH,
                    PROJECT_EXPLORER_CONTEXT_PADDING * 2.0 + PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT,
                )
                .padding(PROJECT_EXPLORER_CONTEXT_PADDING)
                .gap(PROJECT_EXPLORER_CONTEXT_GAP)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Popup { open: true })
        .style(UiStyle::default().class("panel").radius(6.0).visible(false))
}

fn project_context_menu_item(id: &str, label: &str) -> UiDocumentNode {
    context_menu_item(id, label)
}

fn context_menu_item(id: &str, label: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .layout(
            UiLayout::row()
                .width_full()
                .height(PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(8.0),
                    right: ignit_ui::UiLengthPercentage::Length(8.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: label.to_string(),
        })
        .focusable()
        .style(UiStyle::default().class("menu_item"))
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .layout(
                    UiLayout::row()
                        .grow()
                        .shrink(1.0)
                        .height_full()
                        .justify(ignit_ui::UiJustify::Start)
                        .align_items(ignit_ui::UiAlign::Center),
                )
                .text(label)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        )
}

fn is_mobile() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

fn channel_label(id: &str, text: &str) -> UiDocumentNode {
    UiDocumentNode::new(id)
        .text(text)
        .layout(UiLayout::default().width(70.0).shrink(0.0))
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            color: UiColor::token("text_muted"),
            ..Default::default()
        }))
}

fn fill_width(mut node: UiDocumentNode) -> UiDocumentNode {
    node.layout = node.layout.grow().shrink(1.0);
    node
}

fn channel_value_text(prefix: &str, key: &str, value: &str) -> UiDocumentNode {
    fill_width(chrome::text_field(
        format!("{prefix}{key}_value"),
        value,
        false,
        178.0,
    ))
}

fn channel_value_number(
    prefix: &str,
    key: &str,
    value: &str,
    step: f32,
    min: f32,
    max: f32,
) -> UiDocumentNode {
    fill_width(chrome::number_field(
        format!("{prefix}{key}_value"),
        value,
        178.0,
        step,
        Some(min),
        Some(max),
    ))
}

fn channel_texture_dropdown(prefix: &str, key: &str) -> UiDocumentNode {
    let mut node = chrome::dropdown(
        format!("{prefix}{key}_texture"),
        vec!["(Inherited)".to_string()],
        0,
        150.0,
    );
    if let Some(text) = node.style.text.as_mut() {
        text.size = 12.0;
    }
    fill_width(node)
}

fn channel_texture_browse_button(prefix: &str, key: &str) -> UiDocumentNode {
    project_compact_button(&format!("{prefix}{key}_browse"), "Browse…")
}

fn channel_mode_dropdown(prefix: &str, key: &str, options: Vec<String>) -> UiDocumentNode {
    let mut node = chrome::dropdown(format!("{prefix}{key}_mode"), options, 0, 84.0);
    if let Some(text) = node.style.text.as_mut() {
        text.size = 12.0;
    }
    node
}

fn channel_texture_preview(prefix: &str, key: &str) -> UiDocumentNode {
    UiDocumentNode::new(format!("{prefix}{key}_preview"))
        .layout(
            UiLayout::default()
                .size(PREVIEW_CHANNEL_THUMB_SIZE, PREVIEW_CHANNEL_THUMB_SIZE)
                .shrink(0.0),
        )
        .style(
            UiStyle::default()
                .class("panel")
                .radius(3.0)
                .visible(false)
                .image(UiImageStyle::default()),
        )
        .image(UiImage::new(""))
}

fn channel_row(
    prefix: &str,
    key: &str,
    label: &str,
    mode_options: Vec<String>,
    input: UiDocumentNode,
    with_preview: bool,
) -> UiDocumentNode {
    let mut row = UiDocumentNode::new(format!("{prefix}{key}_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(28.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(channel_label(&format!("{prefix}{key}_label"), label))
        .child(channel_mode_dropdown(prefix, key, mode_options))
        .child(input);
    if with_preview {
        row = row.child(channel_texture_preview(prefix, key));
    }
    row
}

fn channel_input_layout() -> UiLayout {
    UiLayout {
        min_width: UiDimension::Length(0.0),
        ..UiLayout::row()
            .grow()
            .height(28.0)
            .gap(4.0)
            .align_items(ignit_ui::UiAlign::Center)
            .shrink(1.0)
    }
}

fn channel_binary_input(prefix: &str, key: &str, value_node: UiDocumentNode) -> UiDocumentNode {
    UiDocumentNode::new(format!("{prefix}{key}_input"))
        .layout(channel_input_layout())
        .child(fill_width(value_node))
        .child(channel_texture_dropdown(prefix, key))
        .child(channel_texture_browse_button(prefix, key))
}

fn channel_texture_input(
    prefix: &str,
    key: &str,
    flat_label: Option<UiDocumentNode>,
) -> UiDocumentNode {
    let mut input =
        UiDocumentNode::new(format!("{prefix}{key}_input")).layout(channel_input_layout());
    if let Some(label) = flat_label {
        input = input.child(fill_width(label));
    }
    input
        .child(channel_texture_dropdown(prefix, key))
        .child(channel_texture_browse_button(prefix, key))
}

fn build_channel_editor(
    prefix: &str,
    root_id: &str,
    reset_id: &str,
    title: &str,
    initially_visible: bool,
) -> UiDocumentNode {
    let mode_value_texture = || vec!["Value".to_string(), "Texture".to_string()];
    let normal_flat = UiDocumentNode::new(format!("{prefix}normal_flat"))
        .text("Geometry normal")
        .layout(UiLayout::default().shrink(1.0))
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            color: UiColor::token("text_muted"),
            ..Default::default()
        }));

    UiDocumentNode::new(root_id)
        .layout(UiLayout::column().width_full().gap(6.0).shrink(0.0))
        .style(UiStyle::default().visible(initially_visible))
        .child(
            UiDocumentNode::new(format!("{prefix}material_title"))
                .text(title)
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 13.0,
                    weight: 600,
                    ..Default::default()
                })),
        )
        .child(channel_row(
            prefix,
            "base_color",
            "Base colour",
            mode_value_texture(),
            channel_binary_input(
                prefix,
                "base_color",
                channel_value_text(prefix, "base_color", "#B3B3B3FF"),
            ),
            true,
        ))
        .child(channel_row(
            prefix,
            "metallic",
            "Metallic",
            mode_value_texture(),
            channel_binary_input(
                prefix,
                "metallic",
                channel_value_number(prefix, "metallic", "0", 0.05, 0.0, 1.0),
            ),
            true,
        ))
        .child(channel_row(
            prefix,
            "roughness",
            "Roughness",
            mode_value_texture(),
            channel_binary_input(
                prefix,
                "roughness",
                channel_value_number(prefix, "roughness", "0.5", 0.05, 0.0, 1.0),
            ),
            true,
        ))
        .child(channel_row(
            prefix,
            "normal",
            "Normal",
            mode_value_texture(),
            channel_texture_input(prefix, "normal", Some(normal_flat)),
            true,
        ))
        .child(channel_row(
            prefix,
            "occlusion",
            "Occlusion",
            mode_value_texture(),
            channel_binary_input(
                prefix,
                "occlusion",
                channel_value_number(prefix, "occlusion", "1", 0.05, 0.0, 1.0),
            ),
            true,
        ))
        .child(channel_row(
            prefix,
            "emissive",
            "Emissive",
            mode_value_texture(),
            channel_binary_input(
                prefix,
                "emissive",
                channel_value_text(prefix, "emissive", "#000000FF"),
            ),
            true,
        ))
        .child(channel_row(
            prefix,
            "alpha",
            "Alpha",
            vec![
                "Opaque".to_string(),
                "Mask".to_string(),
                "Blend".to_string(),
            ],
            fill_width(chrome::number_field(
                format!("{prefix}alpha_factor"),
                "1",
                178.0,
                0.05,
                Some(0.0),
                Some(1.0),
            )),
            false,
        ))
        .child(
            UiDocumentNode::new(format!("{prefix}alpha_cutoff_row"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(28.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(channel_label(
                    &format!("{prefix}alpha_cutoff_label"),
                    "Cutoff",
                ))
                .child(
                    UiDocumentNode::new(format!("{prefix}alpha_cutoff_spacer"))
                        .layout(UiLayout::default().width(84.0).shrink(0.0)),
                )
                .child(fill_width(chrome::number_field(
                    format!("{prefix}alpha_cutoff"),
                    "0.5",
                    178.0,
                    0.05,
                    Some(0.0),
                    Some(1.0),
                ))),
        )
        .child(chrome::button(reset_id, "Reset Material"))
}

fn build_material_editor() -> UiDocumentNode {
    build_channel_editor(
        PREVIEW_CHANNEL_PREFIX,
        MODEL_PREVIEW_MATERIAL_EDITOR,
        "editor_app_preview_material_clear",
        "Material",
        false,
    )
}

fn build_add_material_editor() -> UiDocumentNode {
    build_channel_editor(
        ADD_CHANNEL_PREFIX,
        ADD_MATERIAL_EDITOR,
        ADD_MATERIAL_CLEAR,
        "Material override",
        true,
    )
}

const ADD_SHAPE_OPTIONS: [(&str, &str); 11] = [
    ("Plane", "Plane"),
    ("Cube", "Cube"),
    ("UvSphere", "UV Sphere"),
    ("Icosphere", "Icosphere"),
    ("Cylinder", "Cylinder"),
    ("Cone", "Cone"),
    ("Torus", "Torus"),
    ("Capsule", "Capsule"),
    ("Disk", "Disk"),
    ("Terrain", "Terrain"),
    ("Grid", "Grid"),
];

fn default_add_shape(kind: &str) -> SceneShape {
    match kind {
        "Plane" => SceneShape::Plane {
            size: [4.0, 4.0],
            subdivisions: 2,
        },
        "UvSphere" => SceneShape::UvSphere {
            radius: 0.5,
            segments: 16,
            rings: 8,
        },
        "Icosphere" => SceneShape::Icosphere {
            radius: 0.5,
            subdivisions: 2,
        },
        "Cylinder" => SceneShape::Cylinder {
            radius: 0.5,
            height: 1.0,
            segments: 16,
        },
        "Cone" => SceneShape::Cone {
            radius: 0.5,
            height: 1.0,
            segments: 16,
        },
        "Torus" => SceneShape::Torus {
            major_radius: 0.5,
            minor_radius: 0.2,
            major_segments: 16,
            minor_segments: 8,
        },
        "Capsule" => SceneShape::Capsule {
            radius: 0.3,
            height: 1.0,
            segments: 12,
            rings: 6,
        },
        "Disk" => SceneShape::Disk {
            radius: 0.5,
            segments: 16,
        },
        "Terrain" => SceneShape::Terrain {
            width: 20.0,
            depth: 20.0,
            height: 3.0,
            subdivisions: 32,
            seed: 1,
        },
        "Grid" => SceneShape::Grid {
            width: 2.0,
            depth: 2.0,
            cols: 2,
            rows: 2,
        },
        _ => SceneShape::Box {
            size: [1.0, 1.0, 1.0],
        },
    }
}

fn add_shape_kind_name(shape: &SceneShape) -> &'static str {
    match shape {
        SceneShape::Plane { .. } => "Plane",
        SceneShape::Box { .. } => "Cube",
        SceneShape::UvSphere { .. } => "UvSphere",
        SceneShape::Icosphere { .. } => "Icosphere",
        SceneShape::Cylinder { .. } => "Cylinder",
        SceneShape::Cone { .. } => "Cone",
        SceneShape::Torus { .. } => "Torus",
        SceneShape::Capsule { .. } => "Capsule",
        SceneShape::Disk { .. } => "Disk",
        SceneShape::Terrain { .. } => "Terrain",
        SceneShape::Grid { .. } => "Grid",
    }
}

fn add_shape_kind_index(shape: &SceneShape) -> usize {
    let kind = add_shape_kind_name(shape);
    ADD_SHAPE_OPTIONS
        .iter()
        .position(|(candidate, _)| *candidate == kind)
        .unwrap_or(1)
}

fn add_shape_display_label(shape: &SceneShape) -> &'static str {
    let kind = add_shape_kind_name(shape);
    ADD_SHAPE_OPTIONS
        .iter()
        .find(|(candidate, _)| *candidate == kind)
        .map(|(_, label)| *label)
        .unwrap_or("Shape")
}

fn draft_material_snapshot() -> PbrMaterialSnapshot {
    static SNAPSHOT: std::sync::OnceLock<PbrMaterialSnapshot> = std::sync::OnceLock::new();
    SNAPSHOT
        .get_or_init(|| {
            let material = SceneMaterial::Color {
                albedo: [0.7, 0.7, 0.7, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            }
            .into_material_shader();
            inspect_pbr_material(material.as_ref()).expect("default scene material is PBR")
        })
        .clone()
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

    let pos_row = UiDocumentNode::new(format!("{PREVIEW_ADJUST_PREFIX}position_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(30.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(channel_label(
            &format!("{PREVIEW_ADJUST_PREFIX}position_label"),
            "Import pos",
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}pos_x"),
            "0",
            68.0,
            0.1,
            None,
            None,
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}pos_y"),
            "0",
            68.0,
            0.1,
            None,
            None,
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}pos_z"),
            "0",
            68.0,
            0.1,
            None,
            None,
        ));
    let rot_row = UiDocumentNode::new(format!("{PREVIEW_ADJUST_PREFIX}rotation_row"))
        .layout(
            UiLayout::row()
                .width_full()
                .height(30.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(channel_label(
            &format!("{PREVIEW_ADJUST_PREFIX}rotation_label"),
            "Import rot°",
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}rot_x"),
            "0",
            68.0,
            5.0,
            None,
            None,
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}rot_y"),
            "0",
            68.0,
            5.0,
            None,
            None,
        ))
        .child(chrome::number_field(
            format!("{PREVIEW_ADJUST_PREFIX}rot_z"),
            "0",
            68.0,
            5.0,
            None,
            None,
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
            "Material channels",
            "editor_app_preview_material_header",
        ))
        .child(build_material_editor())
        .child(chrome::section(
            "Import adjustments",
            "editor_app_preview_adjust_header",
        ))
        .child(pos_row)
        .child(rot_row)
        .child(
            UiDocumentNode::new(format!("{PREVIEW_TARGET_PREFIX}row"))
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(30.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(channel_label(
                    &format!("{PREVIEW_TARGET_PREFIX}label"),
                    "Target size",
                ))
                .child(chrome::number_field(
                    format!("{PREVIEW_TARGET_PREFIX}x"),
                    "2",
                    68.0,
                    0.1,
                    Some(0.01),
                    None,
                ))
                .child(chrome::number_field(
                    format!("{PREVIEW_TARGET_PREFIX}y"),
                    "2",
                    68.0,
                    0.1,
                    Some(0.01),
                    None,
                ))
                .child(chrome::number_field(
                    format!("{PREVIEW_TARGET_PREFIX}z"),
                    "2",
                    68.0,
                    0.1,
                    Some(0.01),
                    None,
                )),
        )
        .child(
            UiDocumentNode::new("editor_app_preview_adjust_buttons")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(30.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::button("editor_app_preview_fit", "Fit Size"))
                .child(chrome::button(
                    "editor_app_preview_reset_adjustments",
                    "Reset Import Adjustments",
                )),
        )
        .child(chrome::section(
            "Scene placement",
            "editor_app_preview_scene_header",
        ))
        .child(
            UiDocumentNode::new("editor_app_preview_scene_buttons")
                .layout(UiLayout::column().width_full().gap(4.0).shrink(0.0))
                .child(chrome::button(
                    "editor_app_preview_place",
                    "Place at View Target",
                ))
                .child(chrome::button(
                    "editor_app_preview_reset_transform",
                    "Reset Scene Transform",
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
                .child(chrome::button(
                    "editor_app_preview_isolate",
                    "Isolate Selected",
                ))
                .child(chrome::button("editor_app_preview_reload", "Reload")),
        )
        .child(
            UiDocumentNode::new("editor_app_preview_isolate_hint")
                .text("Isolate hides every other scene object so only the selected object is shown and framed. Press P or Show All to restore the scene.")
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
}

fn build_add_shape_content() -> UiDocumentNode {
    let shape_kind = chrome::dropdown(
        ADD_IMPORT_SHAPE_KIND,
        ADD_SHAPE_OPTIONS
            .iter()
            .map(|(_, label)| (*label).to_string())
            .collect(),
        1,
        220.0,
    );
    UiDocumentNode::new(ADD_SHAPE_CONTENT)
        .layout(UiLayout::column().width_full().gap(8.0).shrink(0.0))
        .child(
            chrome::section("Procedural shape", "editor_app_add_shape_header")
                .style(UiStyle::default()),
        )
        .child(
            UiDocumentNode::new("editor_app_add_shape_row")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(28.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(channel_label("editor_app_add_shape_label", "Shape"))
                .child(fill_width(shape_kind)),
        )
        .child(
            UiDocumentNode::new("editor_app_add_shape_hint")
                .text("Adds the primitive at the view target and selects it. Adjust shape, transform, and material in the Object Settings panel.")
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(chrome::button(ADD_SHAPE_BUTTON, "Add Shape"))
}

fn build_add_shape_2d_content() -> UiDocumentNode {
    let state = AddShape2DState::default();
    let kind = chrome::dropdown(
        ADD_SHAPE_2D_KIND,
        ADD_SHAPE_2D_OPTIONS
            .iter()
            .map(|(_, label)| (*label).to_string())
            .collect(),
        state.kind,
        220.0,
    );
    let edges = chrome::integer_field(ADD_SHAPE_2D_EDGES, state.edges, 90.0, Some(3.0), None);
    let width = chrome::number_field(
        ADD_SHAPE_2D_WIDTH,
        state.width,
        90.0,
        0.1,
        Some(0.001),
        None,
    );
    let height = chrome::number_field(
        ADD_SHAPE_2D_HEIGHT,
        state.height,
        90.0,
        0.1,
        Some(0.001),
        None,
    );
    let color = chrome::text_field(ADD_SHAPE_2D_COLOR, state.color, false, 220.0);
    let label = chrome::text_field(ADD_SHAPE_2D_LABEL, state.label, false, 220.0);

    let row = |id: &str, text: &str, child: UiDocumentNode| {
        UiDocumentNode::new(id)
            .layout(
                UiLayout::row()
                    .width_full()
                    .height(28.0)
                    .gap(4.0)
                    .align_items(ignit_ui::UiAlign::Center)
                    .shrink(0.0),
            )
            .child(channel_label(&format!("{id}_label"), text))
            .child(fill_width(child))
    };

    UiDocumentNode::new(ADD_SHAPE_2D_CONTENT)
        .layout(UiLayout::column().width_full().gap(6.0).shrink(0.0))
        .child(chrome::section("2D shape", "editor_app_add_shape_2d_header").style(UiStyle::default()))
        .child(row("editor_app_add_shape_2d_kind_row", "Shape", kind))
        .child(row("editor_app_add_shape_2d_edges_row", "Edges", edges))
        .child(row("editor_app_add_shape_2d_width_row", "Width", width))
        .child(row("editor_app_add_shape_2d_height_row", "Height", height))
        .child(row("editor_app_add_shape_2d_color_row", "Color", color))
        .child(row("editor_app_add_shape_2d_label_row", "Label", label))
        .child(
            UiDocumentNode::new("editor_app_add_shape_2d_hint")
                .text("Adds a 2D shape at the viewport center and selects it. Edges apply to Polygon shapes; color accepts #RRGGBB or #RRGGBBAA.")
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(
            chrome::section("2D scene", "editor_app_add_shape_2d_scene_header")
                .style(UiStyle::default()),
        )
        .child(
            UiDocumentNode::new("editor_app_add_shape_2d_scene_actions")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(30.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(chrome::button(ADD_SHAPE_2D_GROUP_BUTTON, "Add Group"))
                .child(chrome::button(ADD_SHAPE_2D_CAMERA_BUTTON, "Add Camera"))
                .child(chrome::button(
                    ADD_SHAPE_2D_PHYSICS_BUTTON,
                    "Add Physics",
                )),
        )
        .child(chrome::button(ADD_SHAPE_2D_BUTTON, "Add 2D Shape"))
}

fn build_import_model_content() -> UiDocumentNode {
    let import_buttons = UiDocumentNode::new("editor_app_import_model_buttons")
        .layout(
            UiLayout::row()
                .width_full()
                .height(30.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(chrome::button(ADD_IMPORT_REFRESH_BUTTON, "Refresh"))
        .child(chrome::button(ADD_IMPORT_BUTTON, "Import Model"));
    UiDocumentNode::new(IMPORT_MODEL_CONTENT)
        .layout(UiLayout::column().width_full().gap(8.0).shrink(0.0))
        .child(
            chrome::section("glTF model", "editor_app_import_model_header")
                .style(UiStyle::default()),
        )
        .child(
            UiDocumentNode::new("editor_app_import_path_row")
                .layout(
                    UiLayout::row()
                        .width_full()
                        .height(28.0)
                        .gap(4.0)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(fill_width(chrome::dropdown(
                    ADD_IMPORT_ASSET_DROPDOWN,
                    vec!["(No models found)".to_string()],
                    0,
                    300.0,
                )))
                .child(chrome::button(ADD_IMPORT_BROWSE_BUTTON, "Browse…")),
        )
        .child(import_buttons)
        .child(
            UiDocumentNode::new(ADD_IMPORT_STATUS)
                .text("Models folder not scanned yet")
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(
            chrome::section("Material override", "editor_app_import_material_header")
                .style(UiStyle::default()),
        )
        .child(
            UiDocumentNode::new("editor_app_import_material_hint")
                .text("When non-empty, these PBR settings override every material slot of the imported model.")
                .layout(UiLayout::column().width_full().shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::Word,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
        .child(build_add_material_editor())
}

fn build_floating_dialog(
    id: &str,
    title: &str,
    content_id: &str,
    content: UiDocumentNode,
    rect: UiRect,
) -> UiDocumentNode {
    let mut panel = chrome::panel(id, title, content_id, content, rect.width, rect.height);
    panel.layout.width = UiDimension::Length(rect.width);
    panel.layout.height = UiDimension::Length(rect.height);
    panel.layout.inset = UiEdges {
        left: UiDimension::Length(rect.x),
        right: UiDimension::Auto,
        top: UiDimension::Length(rect.y),
        bottom: UiDimension::Auto,
    };
    panel.style.visible = Some(false);
    if let Some(ignit_ui::UiWidgetSpec::FloatingWindow { open, .. }) = panel.widget.as_mut() {
        *open = false;
    }
    panel
}

fn build_add_shape_panel() -> UiDocumentNode {
    build_floating_dialog(
        ADD_SHAPE_WINDOW,
        "Add Shape",
        ADD_SHAPE_CONTENT,
        build_add_shape_content(),
        UiRect::new(150.0, 72.0, 360.0, 190.0),
    )
}

fn build_add_shape_2d_panel() -> UiDocumentNode {
    build_floating_dialog(
        ADD_SHAPE_2D_WINDOW,
        "Add 2D Shape",
        ADD_SHAPE_2D_CONTENT,
        build_add_shape_2d_content(),
        UiRect::new(160.0, 64.0, 380.0, 430.0),
    )
}

fn build_import_model_panel() -> UiDocumentNode {
    build_floating_dialog(
        IMPORT_MODEL_WINDOW,
        "Import Model",
        IMPORT_MODEL_CONTENT,
        build_import_model_content(),
        UiRect::new(180.0, 84.0, 500.0, 620.0),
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

#[cfg(test)]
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
    scene.add_entity(ignit_procgeo::scene::EntityDescriptor {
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
    scene.add_entity(ignit_procgeo::scene::EntityDescriptor {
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

#[cfg(test)]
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

// ---------------------------------------------------------------------------
// Events and input
// ---------------------------------------------------------------------------

fn raw_is_valid_number(raw: &str) -> bool {
    raw.trim().parse::<f32>().is_ok()
}

fn scene2d_modal_text(modal: &Scene2DModalTransform) -> String {
    let prefix = match modal.tool {
        Scene2DModalTool::Grab => "G",
        Scene2DModalTool::Rotate => "R",
        Scene2DModalTool::Scale => "S",
    };
    let axis = match modal.axis {
        Some('x') => "X",
        Some('y') => "Y",
        _ => "",
    };
    if modal.buffer.is_empty() {
        format!("{prefix}{axis}")
    } else if modal.tool == Scene2DModalTool::Rotate {
        format!("{prefix}{axis}{}°", modal.buffer)
    } else {
        format!("{prefix}{axis}{}", modal.buffer)
    }
}

fn scene2d_apply_modal_now(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    let Some(modal) = state.scene2d_view.modal.clone() else {
        return;
    };
    let viewport = viewport_rect(world).unwrap_or_else(|| UiRect::new(0.0, 0.0, 1440.0, 900.0));
    let camera = scene2d_active_camera(world, &state.scene2d_view);
    let (width, height) = scene2d_viewport_size(viewport);
    let point = camera.screen_to_world(
        cgmath::Point2::new(input.pointer.x - viewport.x, input.pointer.y - viewport.y),
        width,
        height,
    );
    let result = world
        .get_resource_mut::<EditorShell>()
        .and_then(|mut shell| {
            let document = shell
                .active_document_mut()?
                .as_any_mut()
                .downcast_mut::<Scene2DEditorDocument>()?;
            Some(scene2d_apply_modal_transform(
                document,
                &modal,
                [point.x, point.y],
                input.modifiers.ctrl,
            ))
        })
        .unwrap_or(Ok(()));
    if let Err(error) = result {
        state.status = error;
    }
}

fn handle_scene2d_modal_shortcuts(
    world: &mut World,
    state: &mut EditorAppState,
    input: &UiInputState,
) {
    let Some(modal) = state.scene2d_view.modal.clone() else {
        return;
    };
    let mut changed = false;
    if input.key_pressed(UiKey::Escape) {
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.revert_pending();
        }
        state.scene2d_view.modal = None;
        state.status = "2D transform cancelled".to_string();
        return;
    }
    if input.key_pressed(UiKey::Enter) {
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Transform 2D selection");
        }
        state.scene2d_view.modal = None;
        state.status = "Transformed 2D selection".to_string();
        return;
    }
    if input.key_pressed(UiKey::Character('x')) || input.key_pressed(UiKey::Character('X')) {
        state.scene2d_view.modal.as_mut().unwrap().axis = Some('x');
        changed = true;
    }
    if input.key_pressed(UiKey::Character('y')) || input.key_pressed(UiKey::Character('Y')) {
        state.scene2d_view.modal.as_mut().unwrap().axis = Some('y');
        changed = true;
    }
    if input.key_pressed(UiKey::Backspace) {
        if let Some(modal) = state.scene2d_view.modal.as_mut() {
            modal.buffer.pop();
            modal.value = modal.buffer.parse().unwrap_or(0.0);
        }
        changed = true;
    }
    for character in "0123456789.-".chars() {
        if input.key_pressed(UiKey::Character(character)) {
            if let Some(modal) = state.scene2d_view.modal.as_mut() {
                if character == '0' || modal.buffer.len() < 16 {
                    modal.buffer.push(character);
                }
                modal.value = modal.buffer.parse().unwrap_or(0.0);
            }
            changed = true;
        }
    }
    let step = match modal.tool {
        Scene2DModalTool::Grab => 0.1,
        Scene2DModalTool::Rotate => 1.0,
        Scene2DModalTool::Scale => 0.05,
    };
    let mut delta = 0.0;
    if input.key_pressed(UiKey::ArrowLeft) || input.key_pressed(UiKey::ArrowDown) {
        delta -= step;
    }
    if input.key_pressed(UiKey::ArrowRight) || input.key_pressed(UiKey::ArrowUp) {
        delta += step;
    }
    if delta != 0.0 {
        if let Some(modal) = state.scene2d_view.modal.as_mut() {
            modal.value += delta;
            modal.buffer = format!("{:.2}", modal.value);
        }
        changed = true;
    }
    if changed {
        scene2d_apply_modal_now(world, state, input);
        state.inspector_signature.clear();
    }
}

fn toggle_scene2d_isolate(world: &mut World, state: &mut EditorAppState) {
    let primary = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.selection().primary().map(str::to_string));
    state.scene2d_view.isolated = match (&state.scene2d_view.isolated, primary) {
        (None, Some(id)) => Some(id),
        _ => None,
    };
    let Some(scene) = state
        .scene_layer_composed
        .as_ref()
        .and_then(|composed| composed.scene_2d.clone())
        .or_else(|| {
            active_scene2d_document(world).and_then(|document| document.as_scene_2d().cloned())
        })
    else {
        return;
    };
    let revision = state.scene2d_revision;
    clear_scene2d_preview(world, state);
    sync_scene2d_preview(world, state, &scene, revision);
    state.status = if state.scene2d_view.isolated.is_some() {
        "Isolated 2D selection".to_string()
    } else {
        "Showing all 2D objects".to_string()
    };
}

fn handle_shortcuts(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    if state.scene_view.is_transforming() {
        return;
    }
    if active_document_mode(world) == Some(EditorDocumentMode::Scene2d)
        && state.scene2d_view.modal.is_some()
    {
        handle_scene2d_modal_shortcuts(world, state, input);
        return;
    }
    let ctrl = input.modifiers.ctrl;
    if ctrl
        && (input.key_pressed(UiKey::Character('s')) || input.key_pressed(UiKey::Character('S')))
    {
        if input.modifiers.shift {
            save_all(world, state);
        } else {
            save_document(world, state);
        }
    }
    if ctrl
        && (input.key_pressed(UiKey::Character('w')) || input.key_pressed(UiKey::Character('W')))
    {
        close_active(world, state);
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
        if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
            toggle_scene2d_isolate(world, state);
        } else {
            toggle_preview_isolation(world, state);
        }
    }
    if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) && !text_input && !ctrl {
        for (key, tool) in [
            ('1', SceneTransformTool::Move),
            ('2', SceneTransformTool::Rotate),
            ('3', SceneTransformTool::Scale),
        ] {
            if input.key_pressed(UiKey::Character(key)) {
                state.scene2d_view.tool = tool;
            }
        }
        for (key, orientation) in [
            ('4', TransformOrientation::World),
            ('5', TransformOrientation::Local),
        ] {
            if input.key_pressed(UiKey::Character(key)) {
                state.scene2d_view.orientation = orientation;
            }
        }
        if (input.key_pressed(UiKey::Character('g')) || input.key_pressed(UiKey::Character('G')))
            && state.scene2d_view.modal.is_none()
        {
            scene2d_begin_modal(world, state, Scene2DModalTool::Grab);
        }
        if (input.key_pressed(UiKey::Character('r')) || input.key_pressed(UiKey::Character('R')))
            && state.scene2d_view.modal.is_none()
        {
            scene2d_begin_modal(world, state, Scene2DModalTool::Rotate);
        }
        if (input.key_pressed(UiKey::Character('s')) || input.key_pressed(UiKey::Character('S')))
            && state.scene2d_view.modal.is_none()
        {
            scene2d_begin_modal(world, state, Scene2DModalTool::Scale);
        }
    }
    if !text_input
        && !ctrl
        && active_document_mode(world) == Some(EditorDocumentMode::Scene2d)
        && (input.key_pressed(UiKey::Character('c')) || input.key_pressed(UiKey::Character('C')))
    {
        toggle_scene2d_camera_mode(world, state);
    }
    if !text_input
        && !ctrl
        && !state.scene_view.is_flying()
        && (input.key_pressed(UiKey::Character('d')) || input.key_pressed(UiKey::Character('D')))
        && has_any_selection(world, state)
    {
        deselect_all(world, state);
    }
    if !text_input && !ctrl && active_document_mode(world) != Some(EditorDocumentMode::Scene2d) {
        for (key, orientation) in [
            ('4', TransformOrientation::World),
            ('5', TransformOrientation::Local),
            ('6', TransformOrientation::View),
        ] {
            if input.key_pressed(UiKey::Character(key)) {
                set_scene_orientation(state, orientation);
                break;
            }
        }
    }
    if !text_input
        && (input.key_pressed(UiKey::Character('f')) || input.key_pressed(UiKey::Character('F')))
    {
        let focused = if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
            scene2d_focus_selection(world, state)
        } else {
            state.scene_view.focus_selection(world)
        };
        if focused {
            state.status = "Focused selection".to_string();
        }
    }
}

#[cfg(test)]
fn handle_events(world: &mut World, state: &mut EditorAppState, events: &[UiEvent]) {
    handle_events_with_modifiers(world, state, events, UiModifiers::default());
}

fn handle_events_with_modifiers(
    world: &mut World,
    state: &mut EditorAppState,
    events: &[UiEvent],
    modifiers: UiModifiers,
) {
    let unsaved_action = events.iter().find_map(|event| {
        let UiEvent::Click { id, .. } = event else {
            return None;
        };
        matches!(id.as_str(), UNSAVED_SAVE | UNSAVED_DISCARD | UNSAVED_CANCEL)
            .then(|| id.to_string())
    });
    if state.unsaved_prompt.is_some() {
        if let Some(action) = unsaved_action {
            handle_unsaved_dialog_action(world, state, &action);
        }
        return;
    }
    let mut selection = None;
    let mut outliner_click = None;
    let mut activate: Option<DocumentId> = None;
    let mut close_tab: Option<DocumentId> = None;
    let mut toolbar = Vec::new();
    let mut properties = Vec::new();
    let mut preview_channel_events = Vec::new();
    let mut preview_adjust_events = Vec::new();
    let mut preview_commit = false;
    let mut actions = Vec::new();
    let mut rename_submit: Option<String> = None;
    let mut picker_clicked: Option<String> = None;
    let mut picker_close = false;
    let mut picker_clicks: Vec<String> = Vec::new();
    let mut picker_events: Vec<(String, String)> = Vec::new();
    for event in events {
        match event {
            UiEvent::Action { action, .. } => actions.push(action.name.clone()),
            UiEvent::Click { id, .. } => {
                let id = id.as_str();
                if color_picker::is_swatch(id) {
                    picker_clicked = Some(id.to_string());
                } else if color_picker::is_close(COLOR_PICKER_PREFIX, id) {
                    picker_close = true;
                } else if id.starts_with(&format!("{COLOR_PICKER_PREFIX}_")) {
                    picker_clicks.push(id.to_string());
                } else if let Some(raw) = id.strip_prefix(DOC_TAB_CLOSE_PREFIX) {
                    if let Ok(raw) = raw.parse::<u64>() {
                        close_tab = Some(DocumentId(raw));
                    }
                } else if let Some(raw) = id.strip_prefix(DOC_TAB_PREFIX) {
                    if let Ok(raw) = raw.parse::<u64>() {
                        activate = Some(DocumentId(raw));
                    }
                } else if id.starts_with(OUTLINER_TOGGLE_PREFIX) {
                    toolbar.push(id.to_string());
                } else if let Some(index) = id.strip_prefix(OUTLINER_PREFIX) {
                    if let Ok(index) = index.parse::<usize>()
                        && let Some(node) = state.outliner_map.get(index)
                    {
                        selection = Some(node.clone());
                        outliner_click = Some(node.clone());
                    }
                } else if id.starts_with("editor_app_") {
                    toolbar.push(id.to_string());
                }
            }
            UiEvent::ValueChanged { id, value, .. } | UiEvent::Submit { id, value, .. } => {
                let submit = matches!(event, UiEvent::Submit { .. });
                if id.as_str().starts_with(&format!("{COLOR_PICKER_PREFIX}_")) {
                    picker_events.push((id.to_string(), value.clone()));
                } else if id.as_str() == SCENE_SEARCH {
                    if state.outliner_filter != *value {
                        state.outliner_filter = value.clone();
                    }
                } else if id.as_str() == PROJECT_EXPLORER_RENAME_INPUT && submit {
                    rename_submit = Some(value.clone());
                } else if id.as_str() == PROJECT_EXPLORER_SEARCH {
                    if state.project_filter != *value {
                        state.project_filter = value.clone();
                        state.project_selected = None;
                    }
                } else if id.as_str() == ADD_IMPORT_SHAPE_KIND {
                    if let Ok(index) = value.trim().parse::<usize>() {
                        let kind = ADD_SHAPE_OPTIONS
                            .get(index)
                            .map(|(kind, _)| *kind)
                            .unwrap_or("Cube");
                        state.add_shape = default_add_shape(kind);
                    }
                } else if id.as_str() == ADD_SHAPE_2D_KIND {
                    if let Ok(index) = value.trim().parse::<usize>()
                        && index < ADD_SHAPE_2D_OPTIONS.len()
                    {
                        state.add_shape_2d.kind = index;
                    }
                } else if id.as_str() == ADD_SHAPE_2D_EDGES {
                    state.add_shape_2d.edges = value.clone();
                } else if id.as_str() == ADD_SHAPE_2D_WIDTH {
                    state.add_shape_2d.width = value.clone();
                } else if id.as_str() == ADD_SHAPE_2D_HEIGHT {
                    state.add_shape_2d.height = value.clone();
                } else if id.as_str() == ADD_SHAPE_2D_COLOR {
                    state.add_shape_2d.color = value.clone();
                } else if id.as_str() == ADD_SHAPE_2D_LABEL {
                    state.add_shape_2d.label = value.clone();
                } else if let Some(field) = id.as_str().strip_prefix(ADD_CHANNEL_PREFIX) {
                    apply_add_material_channel_event(state, field, value);
                } else if let Some(property) = id.as_str().strip_prefix(INSPECTOR_PREFIX) {
                    properties.push((property.to_string(), value.clone()));
                } else if let Some(field) = id.as_str().strip_prefix(PREVIEW_CHANNEL_PREFIX) {
                    preview_channel_events.push((field.to_string(), value.clone()));
                    preview_commit |= submit;
                } else if let Some(field) = id.as_str().strip_prefix(PREVIEW_ADJUST_PREFIX) {
                    preview_adjust_events.push((field.to_string(), value.clone()));
                    preview_commit |= submit;
                } else if id.as_str() == ADD_IMPORT_ASSET_DROPDOWN {
                    if let Ok(index) = value.trim().parse::<usize>() {
                        state.preview_import_index = index;
                        state.preview_import_assets_signature.clear();
                    }
                } else if let Some(axis) = id.as_str().strip_prefix(PREVIEW_TARGET_PREFIX) {
                    let index = match axis {
                        "x" => Some(0),
                        "y" => Some(1),
                        "z" => Some(2),
                        _ => None,
                    };
                    if let Some(index) = index {
                        state.preview_target_size[index] = value.clone();
                        if submit && raw_is_valid_number(value) {
                            actions.push("preview.fit".to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(value) = rename_submit {
        set_text_field_value(world, PROJECT_EXPLORER_RENAME_INPUT, &value);
        submit_project_rename(world, state);
    }
    if let Some(document) = activate
        && activate_document_tab(world, state, document)
    {
        state.status = format!(
            "Switched to {}",
            world
                .get_resource::<EditorShell>()
                .and_then(|shell| shell.active_document().map(|document| document.title()))
                .unwrap_or_default()
        );
    }
    if let Some(document) = close_tab {
        request_close_document(world, state, document);
    }
    if let Some(node) = selection {
        let ctrl = modifiers.ctrl || modifiers.super_key;
        let plain_click = modifiers.is_empty();
        let now = Instant::now();
        let double_click = plain_click
            && outliner_click.as_deref() == Some(node.as_str())
            && state
                .last_outliner_click
                .as_ref()
                .is_some_and(|(last, at)| {
                    last == &node && now.duration_since(*at) <= Duration::from_millis(350)
                });
        if plain_click && let Some(last_click) = outliner_click {
            state.last_outliner_click = Some((last_click, now));
        }
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Select");
            let current = shell.selection();
            let next = if ctrl {
                let mut next = current;
                next.toggle(node.clone());
                next
            } else if modifiers.shift {
                outliner_shift_selection(
                    &current,
                    &state.outliner_map,
                    &node,
                    state.outliner_anchor.as_deref(),
                )
            } else {
                Selection::single(node.clone())
            };
            if modifiers.shift {
                if state.outliner_anchor.is_none() {
                    state.outliner_anchor = Some(node.clone());
                }
            } else {
                state.outliner_anchor = Some(node.clone());
            }
            shell.select(next);
            let count = shell.selection().len();
            let primary = shell
                .selection()
                .primary()
                .map(str::to_string)
                .unwrap_or_else(|| node.clone());
            state.status = if count > 1 {
                format!("Selected {count} objects ({primary})")
            } else if count == 1 {
                format!("Selected {primary}")
            } else {
                "Cleared selection".to_string()
            };
            if state.scene_view.isolated().is_some() {
                state
                    .scene_view
                    .set_isolated(shell.selection().primary().map(str::to_string));
            }
        }
        state.preview_selected_material = 0;
        state.inspector_signature.clear();
        if double_click && state.scene_view.focus_selection(world) {
            state.status = format!("Focused {node}");
        }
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
            INSPECTOR_PREFIX,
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
        match chrome::parse_property(&kind, &raw) {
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
                        INSPECTOR_PREFIX,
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
            INSPECTOR_PREFIX,
            &id,
            &raw,
        );
    }
    for (field, raw) in preview_channel_events {
        apply_preview_channel_event(world, state, &field, &raw);
    }
    for (field, raw) in preview_adjust_events {
        apply_preview_adjust_event(world, state, &field, &raw);
    }
    if preview_commit && let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.commit_pending("Edit preview adjustment");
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
            stop_audio_preview(world, state);
            request_exit(world, state);
        }
        "editor.undo" => undo(world, state),
        "editor.redo" => redo(world, state),
        "editor.add" => run_command(world, state, EditorCommand::AddItem),
        "editor.add_group" => add_scene_group(world, state),
        "scene.add_2d_camera" => add_2d_scene_component(world, state, true),
        "view.scene2d_camera" => toggle_scene2d_camera_mode(world, state),
        "scene.add_2d_physics" => add_2d_scene_component(world, state, false),
        "scene.physics2d.play" => scene2d_physics_action(world, state, Scene2DPhysicsAction::Play),
        "scene.physics2d.pause" => {
            scene2d_physics_action(world, state, Scene2DPhysicsAction::Pause)
        }
        "scene.physics2d.reset" => {
            scene2d_physics_action(world, state, Scene2DPhysicsAction::Reset)
        }
        "scene.physics2d.step" => scene2d_physics_action(world, state, Scene2DPhysicsAction::Step),
        "scene.physics.toggle" => toggle_scene_physics_preview(world, state),
        "editor.delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "editor.duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "editor.focus" => {
            if state.scene_view.focus_selection(world) {
                state.status = "Focused selection".to_string();
            }
        }
        "scene.tool.move" => set_scene_tool_for_mode(world, state, SceneTransformTool::Move),
        "scene.tool.rotate" => set_scene_tool_for_mode(world, state, SceneTransformTool::Rotate),
        "scene.tool.scale" => set_scene_tool_for_mode(world, state, SceneTransformTool::Scale),
        "scene.reload_layers" => {
            clear_scene_layers(world, state);
            state.status = "Reloading scene layers".to_string();
        }
        "scene.add_shape" => {
            if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
                show_add_shape_2d_window(world, state);
            } else {
                show_add_shape_window(world, state);
            }
        }
        "scene.import_model" | "scene.add_import" | "preview.add_import" => {
            show_import_model_window(world, state)
        }
        "scene.orientation.world" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::World)
        }
        "scene.orientation.local" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::Local)
        }
        "scene.orientation.view" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::View)
        }
        "scene.isolate" | "preview.isolate" => toggle_preview_isolation(world, state),
        "view.viewport" => toggle_viewport(world, state),
        "view.viewport_float" => toggle_floating_viewport(world, state),
        "view.reset_layout" => reset_layout(world, state),
        "view.outliner" | "view.inspector" => focus_dock_window(world, OUTLINER),
        "view.project_explorer" => show_project_explorer(world, state),
        "view.model_preview" => show_model_preview(world, state),
        "preview.fit" => fit_selected_model(world, state),
        "preview.place" => place_selected_model_at_view_target(world, state),
        "preview.reset_adjustments" => reset_selected_import_adjustments(world, state),
        "preview.reset_transform" => reset_selected_model_transform(world, state),
        "preview.reload" => {
            reload_model_preview(state);
            refresh_preview_assets(state);
        }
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
        "view.ecs" => toggle_debug_panel(world, state, 4),
        "view.pipeline" => toggle_debug_panel(world, state, 5),
        "view.audio" => toggle_debug_panel(world, state, 6),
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
    focus_dock_window_on(world, window, UiDockSide::Left);
}

fn focus_dock_window_on(world: &mut World, window: &str, side: UiDockSide) {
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
    if layout.dock_root(id, side).is_ok() {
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
    let _ = kind;
    let loaded = load_document_for_path(&path);
    match loaded {
        Ok(document) => {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.replace_document(id, document);
            }
            match document_mode(world, id) {
                Some(EditorDocumentMode::Ui) => state.ui_revision = u64::MAX,
                Some(EditorDocumentMode::Scene2d) => {
                    state.scene2d_revision = u64::MAX;
                    state.scene2d_view = Scene2DViewState::default();
                    state.scene_layer_signature.clear();
                }
                _ => {
                    state.scene_view.invalidate();
                    state.scene_layer_signature.clear();
                }
            }
            state.inspector_signature.clear();
            state.outliner_document = None;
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
    request_close_document(world, state, id);
}

fn handle_toolbar(world: &mut World, state: &mut EditorAppState, id: &str) {
    if let Some(raw) = id.strip_prefix(DOC_TAB_CLOSE_PREFIX)
        && let Ok(raw) = raw.parse::<u64>()
    {
        request_close_document(world, state, DocumentId(raw));
        return;
    }
    if let Some(raw) = id.strip_prefix(DOC_TAB_PREFIX)
        && let Ok(raw) = raw.parse::<u64>()
    {
        let document = DocumentId(raw);
        if activate_document_tab(world, state, document) {
            let title = world
                .get_resource::<EditorShell>()
                .and_then(|shell| shell.active_document().map(|document| document.title()))
                .unwrap_or_default();
            state.status = format!("Switched to {title}");
        }
        return;
    }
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
    if let Some(parent) = id.strip_prefix(OUTLINER_CONTEXT_MOVE_GROUP_PREFIX) {
        let parent = parent.to_string();
        close_outliner_context_menu(world, state);
        move_scene_selection_to_parent(world, state, Some(parent));
        return;
    }
    if let Some(index) = id.strip_prefix("editor_app_preview_slot_")
        && let Ok(index) = index.parse::<usize>()
    {
        state.preview_selected_material = index;
        ignit_ui::blur(world);
        return;
    }
    if handle_project_explorer_action(world, state, id) {
        return;
    }
    if let Some((prefix, channel)) = parse_channel_browse_id(id) {
        start_texture_picker(world, state, prefix, &channel);
        return;
    }
    match id {
        "editor_app_save" | GLOBAL_SAVE_BUTTON => save_document(world, state),
        "editor_app_save_all" => save_all(world, state),
        GLOBAL_CLOSE_BUTTON => close_active(world, state),
        "editor_app_undo" => undo(world, state),
        "editor_app_redo" => redo(world, state),
        "editor_app_add" => run_command(world, state, EditorCommand::AddItem),
        "editor_app_delete" => run_command(world, state, EditorCommand::RemoveSelection),
        "editor_app_duplicate" => run_command(world, state, EditorCommand::DuplicateSelection),
        "editor_app_debug" => toggle_debug_panels(world, state),
        "editor_app_tool_move" => set_scene_tool_for_mode(world, state, SceneTransformTool::Move),
        "editor_app_tool_rotate" => {
            set_scene_tool_for_mode(world, state, SceneTransformTool::Rotate)
        }
        "editor_app_tool_scale" => set_scene_tool_for_mode(world, state, SceneTransformTool::Scale),
        "editor_app_orientation_world" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::World)
        }
        "editor_app_orientation_local" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::Local)
        }
        "editor_app_orientation_view" => {
            set_scene_orientation_for_mode(world, state, TransformOrientation::View)
        }
        PHYSICS_TOGGLE | "editor_app_physics_toggle_icon" => {
            toggle_scene_physics_preview(world, state)
        }
        SCENE_SEARCH_CLEAR => {
            state.outliner_filter.clear();
            set_text_field_value(world, SCENE_SEARCH, "");
            ignit_ui::blur(world);
        }
        OBJECT_SETTINGS_DESELECT_BUTTON => deselect_all(world, state),
        "editor_app_open_model_preview" => show_model_preview(world, state),
        OUTLINER_ADD_BUTTON => {
            if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
                show_add_shape_2d_window(world, state);
            } else {
                show_add_shape_window(world, state);
            }
        }
        OUTLINER_GROUP_BUTTON => add_scene_group(world, state),
        OUTLINER_CONTEXT_ADD => {
            close_outliner_context_menu(world, state);
            if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
                show_add_shape_2d_window(world, state);
            } else {
                show_add_shape_window(world, state);
            }
        }
        OUTLINER_CONTEXT_ADD_GROUP => {
            close_outliner_context_menu(world, state);
            add_scene_group(world, state);
        }
        OUTLINER_CONTEXT_GROUP => {
            close_outliner_context_menu(world, state);
            group_scene_selection(world, state);
        }
        OUTLINER_CONTEXT_UNGROUP => {
            close_outliner_context_menu(world, state);
            ungroup_scene_selection(world, state);
        }
        OUTLINER_CONTEXT_MOVE_ROOT => {
            close_outliner_context_menu(world, state);
            move_scene_selection_to_parent(world, state, None);
        }
        OUTLINER_CONTEXT_DUPLICATE => {
            close_outliner_context_menu(world, state);
            run_command(world, state, EditorCommand::DuplicateSelection);
        }
        OUTLINER_CONTEXT_DELETE => {
            close_outliner_context_menu(world, state);
            run_command(world, state, EditorCommand::RemoveSelection);
        }
        OUTLINER_IMPORT_BUTTON => show_import_model_window(world, state),
        ADD_SHAPE_BUTTON => add_shape_from_dialog(world, state),
        ADD_SHAPE_2D_BUTTON => add_shape_2d_from_dialog(world, state),
        ADD_SHAPE_2D_GROUP_BUTTON => {
            add_scene_group(world, state);
            state.status = "Add 2D group".to_string();
        }
        ADD_SHAPE_2D_CAMERA_BUTTON => add_2d_scene_component(world, state, true),
        ADD_SHAPE_2D_PHYSICS_BUTTON => add_2d_scene_component(world, state, false),
        ADD_IMPORT_BUTTON => import_model_from_preview(world, state),
        ADD_IMPORT_BROWSE_BUTTON => start_model_picker(world, state),
        ADD_IMPORT_REFRESH_BUTTON => {
            refresh_preview_assets(state);
            state.preview_import_assets_signature.clear();
            state.status = format!("Found {} model asset(s)", state.preview_import_assets.len());
        }
        ADD_MATERIAL_CLEAR => {
            state.add_material = PbrMaterialOverride::default();
            state.status = "Reset new material".to_string();
            ignit_ui::blur(world);
        }
        "editor_app_preview_fit" => fit_selected_model(world, state),
        "editor_app_preview_place" => place_selected_model_at_view_target(world, state),
        "editor_app_preview_reset_adjustments" => reset_selected_import_adjustments(world, state),
        "editor_app_preview_reset_transform" => reset_selected_model_transform(world, state),
        "editor_app_preview_reload" => {
            reload_model_preview(state);
            refresh_preview_assets(state);
        }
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

fn request_close(world: &mut World) {
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.push(EngineEvent::RequestClose);
    }
}

fn active_document_mode(world: &World) -> Option<EditorDocumentMode> {
    world
        .get_resource::<EditorShell>()?
        .active_document()
        .and_then(EditorDocumentMode::from_document)
}

fn document_mode(world: &World, id: DocumentId) -> Option<EditorDocumentMode> {
    world
        .get_resource::<EditorShell>()?
        .document(id)
        .and_then(EditorDocumentMode::from_document)
}

fn clear_active_editor_overlays(world: &mut World, state: &mut EditorAppState) {
    state.ui_pan = None;
    state.ui_drag = None;
    color_picker::close(world, &mut state.color_picker, COLOR_PICKER_PREFIX);
    state.color_picker = None;
    state.preview_selected_material = 0;
    state.preview_path = None;
    state.preview_error = None;
    state.preview_data = None;
    state.preview_summary_signature.clear();
    state.preview_materials_signature.clear();
    state.project_picker = None;
    state.show_object_settings = false;
    state.transform_tooltip.clear();
    state.last_viewport_click = None;
    state.last_outliner_click = None;
    state.outliner_document = None;
    state.outliner_selection = Selection::none();
    state.inspector_signature.clear();
    state.viewport_tabs_signature.clear();
    hide_ui_selection_outline(world);
    hide_scene2d_selection_outline(world);
    hide_scene2d_camera_marker(world);
    clear_scene2d_markers(world);
    state.scene2d_view.pan = None;
    state.scene2d_view.drag = None;
    hide_marker(world);
    set_node_visible(world, TRANSFORM_TOOLBAR, false);
    set_node_visible(world, ORIENTATION_TOOLBAR, false);
    set_node_visible(world, PHYSICS_TOOLBAR, false);
    set_node_visible(world, TRANSFORM_TOOLTIP, false);
    set_node_visible(world, TRANSFORM_HUD, false);
    set_node_visible(world, OBJECT_SETTINGS, false);
}

fn leave_active_view(world: &mut World, state: &mut EditorAppState) {
    clear_ui_preview(world, state);
    clear_scene2d_preview(world, state);
    clear_scene_layers(world, state);
    let Some(active_id) = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_id())
    else {
        state.scene_view.clear(world);
        state.scene_view = SceneViewport::default();
        state.scene2d_view = Scene2DViewState::default();
        state.outliner_expanded.clear();
        clear_active_editor_overlays(world, state);
        return;
    };
    let mode = document_mode(world, active_id);
    let preview = world
        .get_resource::<EditorShell>()
        .map(|shell| *shell.preview())
        .unwrap_or_default();
    let outliner_expanded = std::mem::take(&mut state.outliner_expanded);
    let fly_mode = mode.is_some_and(EditorDocumentMode::is_scene3d) && state.scene_view.is_flying();
    state.scene_view.clear(world);
    let scene_view = std::mem::take(&mut state.scene_view);
    state.scene2d_view.pan = None;
    state.scene2d_view.drag = None;
    let scene2d_view = (mode == Some(EditorDocumentMode::Scene2d))
        .then(|| std::mem::take(&mut state.scene2d_view));
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        *shell.preview_mut() = PreviewSurface::default();
    }
    state.views.insert(
        active_id,
        DocumentViewState {
            scene_view: mode
                .is_some_and(EditorDocumentMode::is_scene3d)
                .then_some(scene_view),
            scene2d_view,
            fly_mode,
            preview,
            outliner_expanded,
        },
    );
    clear_active_editor_overlays(world, state);
}

fn enter_active_view(world: &mut World, state: &mut EditorAppState) {
    clear_ui_preview(world, state);
    clear_scene2d_preview(world, state);
    clear_scene_layers(world, state);
    let Some(active_id) = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.active_id())
    else {
        state.scene_view = SceneViewport::default();
        state.scene2d_view = Scene2DViewState::default();
        state.outliner_expanded.clear();
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            *shell.preview_mut() = PreviewSurface::default();
        }
        state.ui_revision = u64::MAX;
        state.scene2d_revision = u64::MAX;
        state.inspector_signature.clear();
        state.outliner_document = None;
        state.viewport_tabs_signature.clear();
        return;
    };
    let saved = state.views.remove(&active_id).unwrap_or_default();
    let mode = document_mode(world, active_id);
    state.outliner_expanded = saved.outliner_expanded;
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        *shell.preview_mut() = saved.preview;
    }
    if mode.is_some_and(EditorDocumentMode::is_scene3d) {
        state.scene_view = saved.scene_view.unwrap_or_default();
        state.scene2d_view = Scene2DViewState::default();
        if saved.fly_mode && state.visible {
            state
                .scene_view
                .set_camera_mode(world, ViewportCameraMode::Fly);
        }
    } else {
        state.scene_view = SceneViewport::default();
        state.scene2d_view = saved.scene2d_view.unwrap_or_default();
    }
    state.ui_revision = u64::MAX;
    state.scene2d_revision = u64::MAX;
    state.outliner_document = None;
    state.outliner_selection = Selection::none();
    state.inspector_signature.clear();
    state.viewport_tabs_signature.clear();
    state.preview_selected_material = 0;
    state.color_picker = None;
}

fn open_document_in_tab(
    world: &mut World,
    state: &mut EditorAppState,
    document: Box<dyn EditorDocument>,
    path: Option<String>,
) -> DocumentId {
    leave_active_view(world, state);
    let id = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| shell.open_document(document, path))
        .unwrap_or_else(DocumentId::next);
    enter_active_view(world, state);
    id
}

fn activate_document_tab(world: &mut World, state: &mut EditorAppState, id: DocumentId) -> bool {
    let Some(shell) = world.get_resource::<EditorShell>() else {
        return false;
    };
    if shell.document(id).is_none() {
        return false;
    }
    if shell.active_id() == Some(id) {
        return true;
    }
    drop(shell);
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.commit_pending("Edit");
    }
    leave_active_view(world, state);
    let activated = world
        .get_resource_mut::<EditorShell>()
        .is_some_and(|mut shell| shell.activate(id));
    if activated {
        enter_active_view(world, state);
    }
    activated
}

fn close_document_tab(world: &mut World, state: &mut EditorAppState, id: DocumentId) {
    let (exists, active) = world
        .get_resource::<EditorShell>()
        .map(|shell| (shell.document(id).is_some(), shell.active_id() == Some(id)))
        .unwrap_or((false, false));
    if !exists {
        return;
    }
    if active {
        leave_active_view(world, state);
    }
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.close_document(id);
    }
    state.views.remove(&id);
    if active
        || world
            .get_resource::<EditorShell>()
            .is_some_and(|shell| shell.active_id().is_none())
    {
        enter_active_view(world, state);
    }
}

fn close_all_document_tabs(world: &mut World, state: &mut EditorAppState) {
    let ids: Vec<DocumentId> = world
        .get_resource::<EditorShell>()
        .map(|shell| shell.document_ids().to_vec())
        .unwrap_or_default();
    if ids.is_empty() {
        return;
    }
    leave_active_view(world, state);
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        for id in ids {
            shell.close_document(id);
        }
    }
    state.views.clear();
    enter_active_view(world, state);
}

fn unsaved_dialog_content(world: &World, prompt: &UnsavedPrompt) -> (String, String, String) {
    match &prompt.action {
        UnsavedAction::CloseDocument(id) => {
            let title = world
                .get_resource::<EditorShell>()
                .and_then(|shell| shell.document(*id).map(|document| document.title()))
                .unwrap_or_else(|| id.to_string());
            (
                format!("Save changes to \"{title}\" before closing?"),
                "Save".to_string(),
                "Discard".to_string(),
            )
        }
        UnsavedAction::Exit => {
            let dirty = world
                .get_resource::<EditorShell>()
                .map(|shell| {
                    shell
                        .documents()
                        .into_iter()
                        .filter(|document| document.dirty)
                        .count()
                })
                .unwrap_or(0);
            (
                format!(
                    "You have {dirty} document(s) with unsaved changes. Save all changes before exiting?"
                ),
                "Save All".to_string(),
                "Discard All".to_string(),
            )
        }
    }
}

fn set_button_label(world: &mut World, id: &str, value: &str) {
    if let Some(entity) = ui_entity(world, id) {
        let mut changed = false;
        if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>()
            && let Some(widget) = store.get_mut_store().get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::Button { label } = &mut widget.spec
            && label != value
        {
            *label = value.to_string();
            changed = true;
        }
        if changed && let Some(store) = world.get_component_store_mut::<UiDirty>() {
            let store = store.get_mut_store();
            let next = store
                .get_component(entity.index)
                .copied()
                .unwrap_or_default()
                | UiDirty::PAINT;
            store.attach(entity.index, next);
        }
    }
    let label_id = format!("{id}_label");
    set_label(world, &label_id, value);
}

fn release_cursor_for_modal(world: &mut World) {
    if world
        .get_resource::<CursorGrabState>()
        .is_some_and(|state| state.0)
    {
        set_cursor_grabbed(world, false);
    }
}

fn sync_unsaved_dialog(world: &mut World, state: &EditorAppState) {
    let Some(prompt) = state.unsaved_prompt.as_ref() else {
        set_modal_visible(world, UNSAVED_DIALOG, false);
        return;
    };
    let (message, save_label, discard_label) = unsaved_dialog_content(world, prompt);
    set_label(world, UNSAVED_MESSAGE, &message);
    set_button_label(world, UNSAVED_SAVE, &save_label);
    set_button_label(world, UNSAVED_DISCARD, &discard_label);
    release_cursor_for_modal(world);
    set_modal_visible(world, UNSAVED_DIALOG, true);
}

fn open_unsaved_prompt(world: &mut World, state: &mut EditorAppState, action: UnsavedAction) {
    state.unsaved_prompt = Some(UnsavedPrompt { action });
    sync_unsaved_dialog(world, state);
}

fn cancel_unsaved_prompt(world: &mut World, state: &mut EditorAppState) {
    if state.unsaved_prompt.take().is_some() {
        set_modal_visible(world, UNSAVED_DIALOG, false);
        state.status = "Close cancelled".to_string();
    }
}

fn request_close_document(world: &mut World, state: &mut EditorAppState, id: DocumentId) -> bool {
    let Some(dirty) = world
        .get_resource::<EditorShell>()
        .map(|shell| shell.document(id).map(|document| document.is_dirty()))
    else {
        return false;
    };
    let Some(dirty) = dirty else {
        return false;
    };
    if dirty {
        open_unsaved_prompt(world, state, UnsavedAction::CloseDocument(id));
    } else {
        close_document_tab(world, state, id);
        state.status = "Closed document".to_string();
    }
    true
}

fn request_exit(world: &mut World, state: &mut EditorAppState) {
    if state.unsaved_prompt.is_some() {
        sync_unsaved_dialog(world, state);
        return;
    }
    let dirty = world
        .get_resource::<EditorShell>()
        .map(|shell| {
            shell
                .documents()
                .into_iter()
                .filter(|document| document.dirty)
                .count()
        })
        .unwrap_or(0);
    if dirty == 0 {
        request_close(world);
        return;
    }
    open_unsaved_prompt(world, state, UnsavedAction::Exit);
    state.status = format!("{dirty} document(s) have unsaved changes");
}

fn intercept_close_request(world: &mut World) -> bool {
    let Some(mut state) = world
        .get_resource::<EditorAppState>()
        .map(|state| (*state).clone())
    else {
        return false;
    };
    if !state.visible {
        return false;
    }
    if state.unsaved_prompt.is_some() {
        sync_unsaved_dialog(world, &state);
        world.insert_resource(state);
        return true;
    }
    let dirty = world
        .get_resource::<EditorShell>()
        .map(|shell| {
            shell
                .documents()
                .into_iter()
                .filter(|document| document.dirty)
                .count()
        })
        .unwrap_or(0);
    if dirty == 0 {
        return false;
    }
    state.unsaved_prompt = Some(UnsavedPrompt {
        action: UnsavedAction::Exit,
    });
    state.status = format!("{dirty} document(s) have unsaved changes");
    sync_unsaved_dialog(world, &state);
    world.insert_resource(state);
    true
}

fn handle_unsaved_dialog_action(world: &mut World, state: &mut EditorAppState, action_id: &str) {
    let Some(prompt) = state.unsaved_prompt.clone() else {
        return;
    };
    match action_id {
        UNSAVED_CANCEL => cancel_unsaved_prompt(world, state),
        UNSAVED_SAVE => match &prompt.action {
            UnsavedAction::CloseDocument(id) => {
                let id = *id;
                let result = world
                    .get_resource_mut::<EditorShell>()
                    .map(|mut shell| shell.save_document(id))
                    .unwrap_or_else(|| Err("editor shell missing".to_string()));
                match result {
                    Ok(()) => {
                        state.unsaved_prompt = None;
                        set_modal_visible(world, UNSAVED_DIALOG, false);
                        close_document_tab(world, state, id);
                        state.status = "Saved and closed".to_string();
                    }
                    Err(error) => {
                        state.status = format!("Save failed: {error}");
                        notify(
                            world,
                            UiNotificationSeverity::Critical,
                            "Save failed",
                            error,
                            "editor-save",
                        );
                        sync_unsaved_dialog(world, state);
                    }
                }
            }
            UnsavedAction::Exit => {
                let result = world
                    .get_resource_mut::<EditorShell>()
                    .map(|mut shell| shell.save_all())
                    .unwrap_or_else(|| Err("editor shell missing".to_string()));
                match result {
                    Ok(_) => {
                        state.unsaved_prompt = None;
                        set_modal_visible(world, UNSAVED_DIALOG, false);
                        close_all_document_tabs(world, state);
                        state.status = "Saved all documents".to_string();
                        request_close(world);
                    }
                    Err(error) => {
                        state.status = format!("Save all failed: {error}");
                        notify(
                            world,
                            UiNotificationSeverity::Critical,
                            "Save all failed",
                            error,
                            "editor-save-all",
                        );
                        sync_unsaved_dialog(world, state);
                    }
                }
            }
        },
        UNSAVED_DISCARD => {
            state.unsaved_prompt = None;
            set_modal_visible(world, UNSAVED_DIALOG, false);
            match prompt.action {
                UnsavedAction::CloseDocument(id) => {
                    close_document_tab(world, state, id);
                    state.status = "Discarded changes and closed".to_string();
                }
                UnsavedAction::Exit => {
                    close_all_document_tabs(world, state);
                    state.status = "Discarded changes".to_string();
                    request_close(world);
                }
            }
        }
        _ => {}
    }
}

fn open_document_from_path(
    world: &mut World,
    state: &mut EditorAppState,
    path: &str,
) -> Result<DocumentId, String> {
    let resolved = resolve_document_path(path);
    let path = resolved.as_str();
    let existing = world.get_resource::<EditorShell>().and_then(|shell| {
        shell
            .documents()
            .into_iter()
            .find(|document| document.path.as_deref() == Some(path))
            .map(|document| document.id)
    });
    if let Some(id) = existing {
        activate_document_tab(world, state, id);
        state.status = format!("Switched to {path}");
        return Ok(id);
    }
    let document = load_document_for_path(path)?;
    let id = open_document_in_tab(world, state, document, Some(path.to_string()));
    state.status = format!("Opened {path}");
    Ok(id)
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

fn scene2d_physics_action(
    world: &mut World,
    state: &mut EditorAppState,
    action: Scene2DPhysicsAction,
) {
    if !physics_preview::available() {
        state.status =
            "2D physics preview unavailable: rebuild with the physics2d feature".to_string();
        return;
    }
    if active_document_mode(world) != Some(EditorDocumentMode::Scene2d) {
        state.status = "Open a 2D scene to preview physics".to_string();
        return;
    }
    let Some(scene) =
        active_scene2d_document(world).and_then(|document| document.as_scene_2d().cloned())
    else {
        return;
    };
    match action {
        Scene2DPhysicsAction::Play => {
            state.scene2d_physics_playing = true;
            state.status = "2D physics preview playing".to_string();
        }
        Scene2DPhysicsAction::Pause => {
            state.scene2d_physics_playing = false;
            state.status = "2D physics preview paused".to_string();
        }
        Scene2DPhysicsAction::Reset => {
            state.scene2d_physics_playing = false;
            physics_preview::restore_preview(world, &scene, &state.scene2d_preview_entities);
            physics_preview::reset_preview(world, &state.scene2d_preview_entities, &scene, false);
            state.status = "2D physics preview reset".to_string();
        }
        Scene2DPhysicsAction::Step => {
            state.scene2d_physics_playing = false;
            physics_preview::step_preview(world, true, 1.0 / 60.0);
            state.status = "2D physics preview stepped".to_string();
        }
    }
}

fn toggle_scene_physics_preview(world: &mut World, state: &mut EditorAppState) {
    match active_document_mode(world) {
        Some(EditorDocumentMode::Scene2d) => {
            if !physics_preview::available() {
                state.status = "2D physics preview unavailable: rebuild with the physics2d feature"
                    .to_string();
                return;
            }
            let Some(scene) =
                active_scene2d_document(world).and_then(|document| document.as_scene_2d().cloned())
            else {
                return;
            };
            if state.scene2d_physics_playing {
                state.scene2d_physics_playing = false;
                physics_preview::restore_preview(world, &scene, &state.scene2d_preview_entities);
                physics_preview::reset_preview(
                    world,
                    &state.scene2d_preview_entities,
                    &scene,
                    false,
                );
                state.status = "2D physics preview disabled".to_string();
            } else {
                state.scene2d_physics_playing = true;
                physics_preview::restore_preview(world, &scene, &state.scene2d_preview_entities);
                physics_preview::reset_preview(
                    world,
                    &state.scene2d_preview_entities,
                    &scene,
                    true,
                );
                state.status = "2D physics preview enabled".to_string();
            }
        }
        Some(EditorDocumentMode::Scene3d) => {
            if !physics_preview::available_3d() {
                state.status = "3D physics preview unavailable: rebuild with the physics3d feature"
                    .to_string();
                return;
            }
            let host_bodies = physics_preview::host_body_count_3d(world);
            if host_bodies > 0 {
                if state.scene3d_physics_playing {
                    state.scene3d_physics_playing = false;
                    state.scene3d_physics_revision = u64::MAX;
                    physics_preview::clear_preview_3d(world);
                    physics_preview::set_host_paused_3d(world, true);
                    state.status = "3D physics simulation paused".to_string();
                } else {
                    state.scene3d_physics_playing = true;
                    state.scene3d_physics_revision = state.scene_view.revision();
                    physics_preview::set_host_paused_3d(world, false);
                    state.status = format!(
                        "3D physics simulation enabled ({})",
                        if host_bodies == 1 {
                            "1 body".to_string()
                        } else {
                            format!("{host_bodies} bodies")
                        }
                    );
                }
                return;
            }
            if state.scene3d_physics_playing {
                state.scene3d_physics_playing = false;
                state.scene3d_physics_revision = u64::MAX;
                physics_preview::clear_preview_3d(world);
                state.scene_view.invalidate();
                state.status = "3D physics preview disabled".to_string();
            } else {
                let Some(scene) = active_scene(world) else {
                    return;
                };
                let bodies =
                    physics_preview::reset_preview_3d(world, &state.scene_view, &scene, true);
                state.scene3d_physics_playing = true;
                state.scene3d_physics_revision = state.scene_view.revision();
                state.status = if bodies == 0 {
                    "3D physics preview enabled (scene has no physics bodies)".to_string()
                } else {
                    format!("3D physics preview enabled ({bodies} bodies)")
                };
            }
        }
        _ => state.status = "Open a 3D or 2D scene to preview physics".to_string(),
    }
}

fn add_2d_scene_component(world: &mut World, state: &mut EditorAppState, camera: bool) {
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
                        .downcast_mut::<Scene2DEditorDocument>()
                        .ok_or_else(|| "active document is not a 2D scene".to_string())?;
                    if camera {
                        scene.add_camera();
                    } else {
                        scene.add_physics_settings();
                    }
                    Ok(())
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending(if camera {
                    "Add 2D camera"
                } else {
                    "Add 2D physics"
                });
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(()) => {
            if camera {
                "Add 2D camera".to_string()
            } else {
                "Add 2D physics".to_string()
            }
        }
        Err(error) => error,
    };
    state.inspector_signature.clear();
}

fn add_scene_group(world: &mut World, state: &mut EditorAppState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            shell.begin_edit();
            let result = shell
                .active_document_mut()
                .ok_or_else(|| "no active document".to_string())
                .and_then(|document| {
                    if let Some(scene) = document
                        .as_any_mut()
                        .downcast_mut::<Scene2DEditorDocument>()
                    {
                        scene.add_group(ignit_2d::Scene2DGroup {
                            id: None,
                            label: Some("Group".to_string()),
                            transform: ignit_2d::Scene2DTransform::identity(),
                        });
                        return Ok(());
                    }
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

fn group_scene_selection(world: &mut World, state: &mut EditorAppState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            shell.begin_edit();
            let result = shell
                .active_document_mut()
                .ok_or_else(|| "no active document".to_string())
                .and_then(|document| {
                    if let Some(scene) = document
                        .as_any_mut()
                        .downcast_mut::<Scene2DEditorDocument>()
                    {
                        scene.group_selection().map(|_| ())
                    } else if let Some(scene) =
                        document.as_any_mut().downcast_mut::<SceneEditorDocument>()
                    {
                        scene.group_selection().map(|_| ())
                    } else {
                        Err("active document is not a scene".to_string())
                    }
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending("Group selection");
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(()) => "Grouped selection".to_string(),
        Err(error) => error,
    };
    state.inspector_signature.clear();
}

fn ungroup_scene_selection(world: &mut World, state: &mut EditorAppState) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            shell.begin_edit();
            let result = shell
                .active_document_mut()
                .ok_or_else(|| "no active document".to_string())
                .and_then(|document| {
                    if let Some(scene) = document
                        .as_any_mut()
                        .downcast_mut::<Scene2DEditorDocument>()
                    {
                        scene.ungroup_selection()
                    } else if let Some(scene) =
                        document.as_any_mut().downcast_mut::<SceneEditorDocument>()
                    {
                        scene.ungroup_selection()
                    } else {
                        Err("active document is not a scene".to_string())
                    }
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending("Ungroup");
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(count) => format!("Ungrouped {count} group(s)"),
        Err(error) => error,
    };
    state.inspector_signature.clear();
}

fn move_scene_selection_to_parent(
    world: &mut World,
    state: &mut EditorAppState,
    parent: Option<String>,
) {
    let result = world
        .get_resource_mut::<EditorShell>()
        .map(|mut shell| {
            shell.begin_edit();
            let result = shell
                .active_document_mut()
                .ok_or_else(|| "no active document".to_string())
                .and_then(|document| {
                    if let Some(scene) = document
                        .as_any_mut()
                        .downcast_mut::<Scene2DEditorDocument>()
                    {
                        scene.reparent_selection(parent.as_deref())
                    } else if let Some(scene) =
                        document.as_any_mut().downcast_mut::<SceneEditorDocument>()
                    {
                        scene.reparent_selection(parent.as_deref())
                    } else {
                        Err("active document is not a scene".to_string())
                    }
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending(if parent.is_some() {
                    "Move into group"
                } else {
                    "Move to root"
                });
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    state.status = match result {
        Ok(count) => match &parent {
            Some(parent) => format!("Moved {count} object(s) into group '{parent}'"),
            None => format!("Moved {count} object(s) to scene root"),
        },
        Err(error) => error,
    };
    state.inspector_signature.clear();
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
    Scene2d { revision: u64 },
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
    if let Some(scene) = document.as_any().downcast_ref::<Scene2DEditorDocument>() {
        return CenterDocument::Scene2d {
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

fn active_scene2d_document(world: &World) -> Option<SceneDocument> {
    let shell = world.get_resource::<EditorShell>()?;
    shell
        .active_document()?
        .as_any()
        .downcast_ref::<Scene2DEditorDocument>()
        .map(|scene| scene.document().clone())
}

/// Builds a lightweight envelope carrying only the active scene's layers so
/// per-frame layer synchronization never clones large 3D scene payloads.
fn active_scene_layers_document(world: &World) -> Option<(SceneDocument, Option<String>)> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell.active_document()?;
    let path = active_document_path(world);
    if let Some(scene) = document.as_any().downcast_ref::<SceneEditorDocument>() {
        return Some((
            SceneDocument::scene_3d(scene.scene().clone()).with_layers(scene.layers().to_vec()),
            path,
        ));
    }
    if let Some(scene) = document.as_any().downcast_ref::<Scene2DEditorDocument>() {
        return Some((
            SceneDocument::scene_2d(scene.scene().clone()).with_layers(scene.layers().to_vec()),
            path,
        ));
    }
    None
}

fn active_document_path(world: &World) -> Option<String> {
    let shell = world.get_resource::<EditorShell>()?;
    let id = shell.active_id()?;
    shell.document_path(id).map(str::to_string)
}

fn resolved_layer_document_path(world: &World, path: &str) -> String {
    if let Some(owner) = active_document_path(world)
        && !owner.starts_with("Assets/")
        && let Some(parent) = Path::new(&owner).parent()
    {
        let candidate = parent.join(path);
        if candidate.exists() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

fn clear_scene2d_preview(world: &mut World, state: &mut EditorAppState) {
    physics_preview::clear_preview(world);
    clear_scene2d_markers(world);
    if state.scene2d_preview_entities.is_empty()
        && state.scene2d_camera.is_none()
        && state.scene2d_revision == u64::MAX
    {
        return;
    }
    for entity in state.scene2d_preview_entities.drain(..) {
        world.despawn_entity(&entity);
    }
    if let Some(camera) = state.scene2d_camera.take() {
        world.despawn_entity(&camera);
    }
    state.scene2d_revision = u64::MAX;
    if let Some(mut batch) = world.get_resource_mut::<ignit_2d::Scene2DBatch>() {
        batch.clear();
        batch.set_background(None);
    }
}

fn clear_scene2d_overlay_viewport(world: &mut World) {
    let current = world
        .get_resource::<ignit_2d::Scene2DViewport>()
        .map(|viewport| *viewport);
    if current != Some(ignit_2d::Scene2DViewport::default()) {
        world.insert_resource(ignit_2d::Scene2DViewport::default());
    }
}

fn hide_scene_layer_2d_outline(world: &mut World) {
    set_node_visible(world, SCENE_LAYER_2D_OUTLINE, false);
}

fn update_scene_layer_2d_overlay(world: &mut World) {
    let Some(viewport) = viewport_rect(world) else {
        clear_scene2d_overlay_viewport(world);
        hide_scene_layer_2d_outline(world);
        return;
    };
    let base_aspect = (viewport.width / viewport.height.max(1.0)).max(0.01);
    let overlay = ignit_2d::Scene2DViewport::bottom_right(base_aspect, 16.0 / 9.0, 0.32, 0.02);
    let [x, y, width, height] =
        overlay.resolve([viewport.x, viewport.y, viewport.width, viewport.height]);
    world.insert_resource(overlay);
    set_overlay_layout(world, SCENE_LAYER_2D_OUTLINE, x, y, width, height);
    set_node_visible(world, SCENE_LAYER_2D_OUTLINE, true);
}

fn sync_scene_layer_2d_preview(
    world: &mut World,
    state: &mut EditorAppState,
    scene: &ignit_2d::Scene2D,
    revision: u64,
) {
    clear_scene2d_preview(world, state);
    if world.get_resource::<ignit_2d::Scene2DBatch>().is_none() {
        world.insert_resource(ignit_2d::Scene2DBatch::default());
    }
    if let Some(mut batch) = world.get_resource_mut::<ignit_2d::Scene2DBatch>() {
        batch.set_background(scene.background);
    }
    for shape in &scene.shapes {
        let entity = world.spawn_entity();
        let runtime = Shape2D::from_scene_2d(shape);
        let transform = Transform2D::from(scene.shape_world_transform(shape));
        let _ = world.attach_component(&entity, runtime);
        let _ = world.attach_component(&entity, transform);
        state.scene2d_preview_entities.push(entity);
    }
    let camera_entity = world.spawn_entity();
    let camera = scene
        .camera
        .as_ref()
        .map(Camera2DComponent::from_scene_2d)
        .unwrap_or_else(|| Camera2DComponent(Camera2D::default()));
    let _ = world.attach_component(&camera_entity, camera);
    world.insert_resource(ActiveCamera2D(camera_entity));
    state.scene2d_camera = Some(camera_entity);
    state.scene2d_revision = revision;
    let mut extract = ignit_app::Extract2DSystem::new();
    let mut commands = ignit_ecs::Commands::new();
    ignit_ecs::System::run(&mut extract, world, &mut commands);
    let _ = commands.flush(world);
}

fn clear_scene_layers(world: &mut World, state: &mut EditorAppState) {
    if state.scene_layer_roots.is_empty() && state.scene_layer_signature.is_empty() {
        return;
    }
    ignit_ui::despawn_document(world, SCENE_UI_LAYERS);
    state.scene_layer_roots.clear();
    state.scene_layer_signature.clear();
    state.scene_layer_composed = None;
}

struct EditorSceneSource {
    base_dir: Option<PathBuf>,
}

fn editor_scene_source(owner_path: Option<&str>) -> EditorSceneSource {
    let base_dir = owner_path
        .filter(|path| !path.starts_with("Assets/"))
        .and_then(|path| Path::new(path).parent().map(Path::to_path_buf))
        .filter(|dir| !dir.as_os_str().is_empty());
    EditorSceneSource { base_dir }
}

impl SceneDocumentSource for EditorSceneSource {
    fn read_scene_source(&self, path: &str) -> Result<String, SceneDocumentError> {
        if let Some(base) = &self.base_dir
            && let Ok(source) = std::fs::read_to_string(base.join(path))
        {
            return Ok(source);
        }
        if let Ok(source) = std::fs::read_to_string(path) {
            return Ok(source);
        }
        if let Ok(manager) = ignit_file_manager::FileManager::global()
            && let Ok(source) = manager.read_asset_to_string(path)
        {
            return Ok(source);
        }
        if let Ok(source) = std::fs::read_to_string(Path::new("Assets").join(path)) {
            return Ok(source);
        }
        Err(SceneDocumentError::MissingScene {
            path: path.to_string(),
            referenced_by: None,
            layer_id: None,
        })
    }
}

fn sync_scene_layers(
    world: &mut World,
    state: &mut EditorAppState,
    document: &SceneDocument,
    path: Option<&str>,
) {
    let signature = format!(
        "{}|{}",
        path.unwrap_or(""),
        document
            .layers
            .iter()
            .map(|layer| format!(
                "{}:{}:{}:{}",
                layer.id,
                layer.path,
                layer.visible,
                layer.label.as_deref().unwrap_or("")
            ))
            .collect::<Vec<_>>()
            .join(";")
    );
    if signature != state.scene_layer_signature {
        clear_scene_layers(world, state);
        state.scene_layer_signature = signature;
        if !document.layers.is_empty() {
            let source = editor_scene_source(path);
            match resolve_scene_document_data(document.clone(), path, &source) {
                Ok(resolved) => {
                    let composed = compose_resolved_scene(&resolved);
                    if !composed.diagnostics.is_empty() {
                        state.status = format!("Scene layers: {}", composed.diagnostics_text());
                    }
                    state.scene_layer_composed = Some(composed);
                    state.scene_layer_revision = state.scene_layer_revision.wrapping_add(1);
                    let viewport = viewport_rect(world)
                        .unwrap_or_else(|| UiRect::new(0.0, 0.0, 1280.0, 720.0));
                    match spawn_resolved_ui_layers(
                        world,
                        &resolved,
                        SCENE_UI_LAYERS,
                        SCENE_UI_LAYER_PREFIX,
                        viewport,
                        SCENE_UI_LAYER_ORDER,
                    ) {
                        Ok(layers) => state.scene_layer_roots = layers,
                        Err(error) => {
                            state.status = format!("Scene layers: {error}");
                        }
                    }
                }
                Err(error) => {
                    state.scene_layer_composed = None;
                    state.status = format!("Scene layers: {error}");
                }
            }
        }
    }
    apply_ui_layer_views(
        world,
        &state.scene_layer_roots,
        viewport_rect(world),
        SCENE_UI_LAYER_ORDER,
    );
}

fn scene2d_camera(view: &Scene2DViewState) -> Camera2D {
    Camera2D::orthographic_at(Point2::new(view.eye[0], view.eye[1]), view.zoom.max(1.0))
}

fn scene2d_active_camera_from(
    view: &Scene2DViewState,
    document: Option<&Scene2DEditorDocument>,
) -> Camera2D {
    if view.camera_mode == Scene2DCameraMode::Scene
        && let Some(camera) = document.and_then(|document| document.scene().camera.as_ref())
    {
        return Camera2D::from(camera);
    }
    scene2d_camera(view)
}

fn scene2d_active_camera(world: &World, view: &Scene2DViewState) -> Camera2D {
    let shell = world.get_resource::<EditorShell>();
    let document = shell.as_ref().and_then(|shell| {
        shell
            .active_document()?
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
    });
    scene2d_active_camera_from(view, document)
}

#[derive(Clone, Copy, Debug)]
struct Scene2DGizmoGeometry {
    origin: [f32; 2],
    x_end: [f32; 2],
    y_end: [f32; 2],
    radius: f32,
}

const SCENE_2D_GIZMO_LENGTH: f32 = 72.0;
const SCENE_2D_GIZMO_RADIUS: f32 = 70.0;

fn scene2d_primary_world(
    document: &Scene2DEditorDocument,
) -> Option<(String, ignit_2d::Scene2DTransform)> {
    let primary = document.selection().primary()?.to_string();
    document
        .scene()
        .world_transform(&primary)
        .map(|world| (primary, world))
}

fn scene2d_gizmo_geometry(
    document: &Scene2DEditorDocument,
    view: &Scene2DViewState,
    camera: &Camera2D,
    viewport: UiRect,
) -> Option<Scene2DGizmoGeometry> {
    let (_, world) = scene2d_primary_world(document)?;
    let (width, height) = scene2d_viewport_size(viewport);
    let pivot = [world.position[0], world.position[1]];
    let origin = camera.world_to_screen(cgmath::Point2::new(pivot[0], pivot[1]), width, height);
    let origin = [origin.x, origin.y];
    let rotation = if view.orientation == TransformOrientation::Local {
        world.rotation
    } else {
        0.0
    };
    let (sin, cos) = rotation.sin_cos();
    let axes = [[cos, sin], [-sin, cos]];
    let mut directions = [[1.0, 0.0], [0.0, 1.0]];
    for (slot, axis) in directions.iter_mut().zip(axes) {
        let tip_world = [pivot[0] + axis[0], pivot[1] + axis[1]];
        let tip = camera.world_to_screen(
            cgmath::Point2::new(tip_world[0], tip_world[1]),
            width,
            height,
        );
        let delta = [tip.x - origin[0], tip.y - origin[1]];
        let length = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
        if length > 1.0e-4 {
            *slot = [delta[0] / length, delta[1] / length];
        }
    }
    Some(Scene2DGizmoGeometry {
        origin,
        x_end: [
            origin[0] + directions[0][0] * SCENE_2D_GIZMO_LENGTH,
            origin[1] + directions[0][1] * SCENE_2D_GIZMO_LENGTH,
        ],
        y_end: [
            origin[0] + directions[1][0] * SCENE_2D_GIZMO_LENGTH,
            origin[1] + directions[1][1] * SCENE_2D_GIZMO_LENGTH,
        ],
        radius: SCENE_2D_GIZMO_RADIUS,
    })
}

fn distance_to_segment(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length_sq = dx * dx + dy * dy;
    let t = if length_sq <= f32::EPSILON {
        0.0
    } else {
        (((point[0] - start[0]) * dx + (point[1] - start[1]) * dy) / length_sq).clamp(0.0, 1.0)
    };
    let px = start[0] + dx * t;
    let py = start[1] + dy * t;
    ((point[0] - px).powi(2) + (point[1] - py).powi(2)).sqrt()
}

fn scene2d_gizmo_hit(
    document: &Scene2DEditorDocument,
    view: &Scene2DViewState,
    camera: &Camera2D,
    viewport: UiRect,
    pointer: [f32; 2],
) -> Option<Scene2DGizmoHandle> {
    let geometry = scene2d_gizmo_geometry(document, view, camera, viewport)?;
    let distance_to_origin = ((pointer[0] - geometry.origin[0]).powi(2)
        + (pointer[1] - geometry.origin[1]).powi(2))
    .sqrt();
    match view.tool {
        SceneTransformTool::Move => {
            if distance_to_origin < 11.0 {
                Some(Scene2DGizmoHandle::MoveCenter)
            } else if distance_to_segment(pointer, geometry.origin, geometry.x_end) < 9.0 {
                Some(Scene2DGizmoHandle::MoveX)
            } else if distance_to_segment(pointer, geometry.origin, geometry.y_end) < 9.0 {
                Some(Scene2DGizmoHandle::MoveY)
            } else {
                None
            }
        }
        SceneTransformTool::Rotate => {
            if (distance_to_origin - geometry.radius).abs() < 10.0 {
                Some(Scene2DGizmoHandle::Rotate)
            } else {
                None
            }
        }
        SceneTransformTool::Scale => {
            if distance_to_origin < 11.0 {
                Some(Scene2DGizmoHandle::ScaleCenter)
            } else if distance_to_segment(pointer, geometry.origin, geometry.x_end) < 10.0 {
                Some(Scene2DGizmoHandle::ScaleX)
            } else if distance_to_segment(pointer, geometry.origin, geometry.y_end) < 10.0 {
                Some(Scene2DGizmoHandle::ScaleY)
            } else {
                None
            }
        }
    }
}

fn snap_value(value: f32, step: f32, snap: bool) -> f32 {
    if snap && step > 0.0 {
        (value / step).round() * step
    } else {
        value
    }
}

fn rotate_point(point: [f32; 2], pivot: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    let x = point[0] - pivot[0];
    let y = point[1] - pivot[1];
    [pivot[0] + x * cos - y * sin, pivot[1] + x * sin + y * cos]
}

fn scene2d_apply_transform_delta(
    document: &mut Scene2DEditorDocument,
    base: &[(String, ignit_2d::Scene2DTransform)],
    handle: Scene2DGizmoHandle,
    start_world: [f32; 2],
    current_world: [f32; 2],
    pivot: [f32; 2],
    snap: bool,
) -> Result<(), String> {
    let mut targets = Vec::with_capacity(base.len());
    match handle {
        Scene2DGizmoHandle::MoveX | Scene2DGizmoHandle::MoveY | Scene2DGizmoHandle::MoveCenter => {
            let mut delta = [
                current_world[0] - start_world[0],
                current_world[1] - start_world[1],
            ];
            if handle == Scene2DGizmoHandle::MoveX {
                delta[1] = 0.0;
            } else if handle == Scene2DGizmoHandle::MoveY {
                delta[0] = 0.0;
            }
            delta[0] = snap_value(delta[0], 0.25, snap);
            delta[1] = snap_value(delta[1], 0.25, snap);
            for (id, transform) in base {
                let mut next = *transform;
                next.position[0] += delta[0];
                next.position[1] += delta[1];
                targets.push((id.clone(), next));
            }
        }
        Scene2DGizmoHandle::Rotate => {
            let start_angle = (start_world[1] - pivot[1]).atan2(start_world[0] - pivot[0]);
            let current_angle = (current_world[1] - pivot[1]).atan2(current_world[0] - pivot[0]);
            let delta = snap_value(current_angle - start_angle, 15f32.to_radians(), snap);
            for (id, transform) in base {
                let angle = delta.to_degrees();
                let snapped = snap_value(angle, 15.0, snap).to_radians();
                let mut next = *transform;
                next.position = rotate_point(next.position, pivot, snapped);
                next.rotation += snapped;
                targets.push((id.clone(), next));
            }
        }
        Scene2DGizmoHandle::ScaleX
        | Scene2DGizmoHandle::ScaleY
        | Scene2DGizmoHandle::ScaleCenter => {
            let start_vector = [start_world[0] - pivot[0], start_world[1] - pivot[1]];
            let current_vector = [current_world[0] - pivot[0], current_world[1] - pivot[1]];
            let start_length =
                (start_vector[0] * start_vector[0] + start_vector[1] * start_vector[1]).sqrt();
            let current_length = (current_vector[0] * current_vector[0]
                + current_vector[1] * current_vector[1])
                .sqrt();
            let mut factor = if start_length > 1.0e-4 {
                current_length / start_length
            } else {
                1.0
            };
            factor = snap_value(factor, 0.1, snap).max(0.05);
            for (id, transform) in base {
                let mut next = *transform;
                match handle {
                    Scene2DGizmoHandle::ScaleX => next.scale[0] *= factor,
                    Scene2DGizmoHandle::ScaleY => next.scale[1] *= factor,
                    _ => {
                        next.scale[0] *= factor;
                        next.scale[1] *= factor;
                    }
                }
                targets.push((id.clone(), next));
            }
        }
    }
    document.apply_selected_world_transforms(&targets)
}

fn scene2d_apply_modal_transform(
    document: &mut Scene2DEditorDocument,
    modal: &Scene2DModalTransform,
    current_world: [f32; 2],
    snap: bool,
) -> Result<(), String> {
    let mut targets = Vec::with_capacity(modal.base_transforms.len());
    match modal.tool {
        Scene2DModalTool::Grab => {
            let mut delta = if modal.buffer.is_empty() {
                [
                    current_world[0] - modal.start_world[0],
                    current_world[1] - modal.start_world[1],
                ]
            } else {
                match modal.axis {
                    Some('y') => [0.0, modal.value],
                    _ => [modal.value, 0.0],
                }
            };
            if modal.axis == Some('x') {
                delta[1] = 0.0;
            } else if modal.axis == Some('y') {
                delta[0] = 0.0;
            }
            delta[0] = snap_value(delta[0], 0.25, snap);
            delta[1] = snap_value(delta[1], 0.25, snap);
            for (id, transform) in &modal.base_transforms {
                let mut next = *transform;
                next.position[0] += delta[0];
                next.position[1] += delta[1];
                targets.push((id.clone(), next));
            }
        }
        Scene2DModalTool::Rotate => {
            let angle = if modal.buffer.is_empty() {
                let start = (modal.start_world[1] - modal.pivot[1])
                    .atan2(modal.start_world[0] - modal.pivot[0]);
                let current =
                    (current_world[1] - modal.pivot[1]).atan2(current_world[0] - modal.pivot[0]);
                current - start
            } else {
                modal.value.to_radians()
            };
            let angle = snap_value(angle.to_degrees(), 15.0, snap).to_radians();
            for (id, transform) in &modal.base_transforms {
                let mut next = *transform;
                next.position = rotate_point(next.position, modal.pivot, angle);
                next.rotation += angle;
                targets.push((id.clone(), next));
            }
        }
        Scene2DModalTool::Scale => {
            let factor = if modal.buffer.is_empty() {
                let start = (modal.start_world[0] - modal.pivot[0]).abs()
                    + (modal.start_world[1] - modal.pivot[1]).abs();
                let current = (current_world[0] - modal.pivot[0]).abs()
                    + (current_world[1] - modal.pivot[1]).abs();
                if start > 1.0e-4 { current / start } else { 1.0 }
            } else {
                modal.value
            };
            let factor = snap_value(factor, 0.1, snap).max(0.05);
            for (id, transform) in &modal.base_transforms {
                let mut next = *transform;
                if modal.axis == Some('x') {
                    next.scale[0] *= factor;
                } else if modal.axis == Some('y') {
                    next.scale[1] *= factor;
                } else {
                    next.scale[0] *= factor;
                    next.scale[1] *= factor;
                }
                targets.push((id.clone(), next));
            }
        }
    }
    document.apply_selected_world_transforms(&targets)
}

fn scene2d_selection_center(document: &Scene2DEditorDocument) -> Option<[f32; 2]> {
    let mut min = [f32::INFINITY, f32::INFINITY];
    let mut max = [f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (id, transform) in document.selected_world_transforms() {
        if let Some(shape) = document.scene().shape(&id) {
            let world = Transform2D::from(transform);
            for vertex in shape.vertices() {
                let point = world
                    .transform_point(cgmath::Vector2::new(vertex.position[0], vertex.position[1]));
                min[0] = min[0].min(point.x);
                min[1] = min[1].min(point.y);
                max[0] = max[0].max(point.x);
                max[1] = max[1].max(point.y);
            }
        } else {
            min[0] = min[0].min(transform.position[0]);
            min[1] = min[1].min(transform.position[1]);
            max[0] = max[0].max(transform.position[0]);
            max[1] = max[1].max(transform.position[1]);
        }
    }
    if min[0].is_finite() && max[0].is_finite() {
        Some([(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5])
    } else {
        None
    }
}

fn scene2d_focus_selection(world: &mut World, state: &mut EditorAppState) -> bool {
    let Some(document) = world.get_resource::<EditorShell>().and_then(|shell| {
        shell
            .active_document()?
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .cloned()
    }) else {
        return false;
    };
    let Some(center) = scene2d_selection_center(&document) else {
        return false;
    };
    state.scene2d_view.eye = center;
    state.scene2d_view.camera_mode = Scene2DCameraMode::Editor;
    update_scene2d_camera(world, state);
    update_scene2d_camera_marker(world, state);
    true
}

fn scene2d_begin_modal(world: &mut World, state: &mut EditorAppState, tool: Scene2DModalTool) {
    let Some(document) = world.get_resource::<EditorShell>().and_then(|shell| {
        shell
            .active_document()?
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .cloned()
    }) else {
        return;
    };
    let base_transforms = document.selected_world_transforms();
    if base_transforms.is_empty() {
        return;
    }
    let Some((_, primary)) = scene2d_primary_world(&document) else {
        return;
    };
    let viewport = viewport_rect(world).unwrap_or_else(|| UiRect::new(0.0, 0.0, 1440.0, 900.0));
    let camera = scene2d_active_camera(world, &state.scene2d_view);
    let (width, height) = scene2d_viewport_size(viewport);
    let pointer = UiPoint::new(viewport.x + width * 0.5, viewport.y + height * 0.5);
    let start_world = {
        let point = camera.screen_to_world(
            cgmath::Point2::new(pointer.x - viewport.x, pointer.y - viewport.y),
            width,
            height,
        );
        [point.x, point.y]
    };
    state.scene2d_view.modal = Some(Scene2DModalTransform {
        tool,
        axis: None,
        buffer: String::new(),
        value: 0.0,
        pivot: [primary.position[0], primary.position[1]],
        start_world,
        base_transforms,
    });
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.begin_edit();
    }
}

fn set_active_scene_tool(state: &mut EditorAppState, tool: SceneTransformTool) {
    state.scene2d_view.tool = tool;
}

fn set_active_scene_orientation(state: &mut EditorAppState, orientation: TransformOrientation) {
    if orientation != TransformOrientation::View {
        state.scene2d_view.orientation = orientation;
    }
}

fn toggle_scene2d_camera_mode(world: &mut World, state: &mut EditorAppState) {
    if active_document_mode(world) != Some(EditorDocumentMode::Scene2d) {
        return;
    }
    let has_camera = active_scene2d_document(world)
        .and_then(|document| document.as_scene_2d().map(|scene| scene.camera.is_some()))
        .unwrap_or(false);
    if !has_camera {
        state.status = "Scene camera unavailable: add a 2D camera first".to_string();
        return;
    }
    state.scene2d_view.camera_mode = match state.scene2d_view.camera_mode {
        Scene2DCameraMode::Editor => Scene2DCameraMode::Scene,
        Scene2DCameraMode::Scene => Scene2DCameraMode::Editor,
    };
    update_scene2d_camera(world, state);
    update_scene2d_camera_marker(world, state);
    state.status = match state.scene2d_view.camera_mode {
        Scene2DCameraMode::Editor => "2D editor camera".to_string(),
        Scene2DCameraMode::Scene => "2D scene camera".to_string(),
    };
}

fn update_scene2d_camera(world: &mut World, state: &EditorAppState) {
    let Some(camera_entity) = state.scene2d_camera else {
        return;
    };
    let camera = scene2d_active_camera(world, &state.scene2d_view);
    if let Some(store) = world.get_component_store_mut::<Camera2DComponent>()
        && let Some(component) = store.get_mut_store().get_component_mut(camera_entity.index)
    {
        component.0 = camera;
    }
    if !world
        .get_resource::<ActiveCamera2D>()
        .is_some_and(|active| active.0 == camera_entity)
    {
        world.insert_resource(ActiveCamera2D(camera_entity));
    }
}

fn sync_scene2d_preview(
    world: &mut World,
    state: &mut EditorAppState,
    scene: &ignit_2d::Scene2D,
    revision: u64,
) {
    clear_scene2d_preview(world, state);
    if !state.scene2d_view.initialized {
        if let Some(camera) = &scene.camera {
            match &camera.projection {
                ignit_2d::Scene2DCameraProjection::Orthographic { eye, zoom, .. } => {
                    state.scene2d_view.eye = *eye;
                    state.scene2d_view.zoom = zoom.max(1.0);
                }
                ignit_2d::Scene2DCameraProjection::Perspective { eye, .. } => {
                    state.scene2d_view.eye = [eye[0], eye[1]];
                    state.scene2d_view.zoom = 100.0;
                }
            }
            state.scene2d_view.camera_mode = Scene2DCameraMode::Scene;
        } else {
            state.scene2d_view.camera_mode = Scene2DCameraMode::Editor;
        }
        state.scene2d_view.initialized = true;
    }
    if world.get_resource::<ignit_2d::Scene2DBatch>().is_none() {
        world.insert_resource(ignit_2d::Scene2DBatch::default());
    }
    if let Some(mut batch) = world.get_resource_mut::<ignit_2d::Scene2DBatch>() {
        batch.set_background(scene.background);
    }
    for shape in &scene.shapes {
        let entity = world.spawn_entity();
        let mut runtime = Shape2D::from_scene_2d(shape);
        if let Some(isolated) = state.scene2d_view.isolated.as_deref() {
            runtime.visible = shape.id.as_deref() == Some(isolated);
        }
        let transform = Transform2D::from(scene.shape_world_transform(shape));
        let _ = world.attach_component(&entity, runtime);
        let _ = world.attach_component(&entity, transform);
        state.scene2d_preview_entities.push(entity);
    }
    physics_preview::reset_preview(
        world,
        &state.scene2d_preview_entities,
        scene,
        state.scene2d_physics_playing,
    );
    let camera_entity = world.spawn_entity();
    let active_camera = scene2d_active_camera_from(
        &state.scene2d_view,
        world
            .get_resource::<EditorShell>()
            .and_then(|shell| {
                shell
                    .active_document()?
                    .as_any()
                    .downcast_ref::<Scene2DEditorDocument>()
                    .cloned()
            })
            .as_ref(),
    );
    let _ = world.attach_component(&camera_entity, Camera2DComponent(active_camera));
    world.insert_resource(ActiveCamera2D(camera_entity));
    state.scene2d_camera = Some(camera_entity);
    state.scene2d_revision = revision;
    let mut extract = ignit_app::Extract2DSystem::new();
    let mut commands = ignit_ecs::Commands::new();
    ignit_ecs::System::run(&mut extract, world, &mut commands);
    let _ = commands.flush(world);
}

fn scene2d_viewport_size(viewport: UiRect) -> (f32, f32) {
    (viewport.width.max(1.0), viewport.height.max(1.0))
}

fn point_in_polygon(point: cgmath::Point2<f32>, vertices: &[cgmath::Vector2<f32>]) -> bool {
    if vertices.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = vertices.len() - 1;
    for current in 0..vertices.len() {
        let a = vertices[current];
        let b = vertices[previous];
        if ((a.y > point.y) != (b.y > point.y))
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn scene2d_shape_contains(
    shape: &Scene2DShape,
    world_transform: ignit_2d::Scene2DTransform,
    point: cgmath::Point2<f32>,
) -> bool {
    if !shape.visible {
        return false;
    }
    if let Some(clip) = shape.clip
        && (point.x < clip.min[0]
            || point.x > clip.max[0]
            || point.y < clip.min[1]
            || point.y > clip.max[1])
    {
        return false;
    }
    let runtime = Shape2D::from_scene_2d(shape);
    let transform = Transform2D::from(world_transform);
    let vertices: Vec<cgmath::Vector2<f32>> = runtime
        .vertices()
        .iter()
        .map(|vertex| {
            transform.transform_point(cgmath::Vector2::new(vertex.position[0], vertex.position[1]))
        })
        .collect();
    point_in_polygon(point, &vertices)
}

fn pick_scene2d_shape(
    scene: &ignit_2d::Scene2D,
    point: cgmath::Point2<f32>,
    isolated: Option<&str>,
) -> Option<String> {
    let mut shapes: Vec<&Scene2DShape> = scene.shapes.iter().collect();
    shapes.sort_by(|a, b| b.z.total_cmp(&a.z));
    shapes
        .into_iter()
        .filter(|shape| {
            isolated.is_none_or(|id| shape.id.as_deref() == Some(id))
                && scene2d_shape_contains(shape, scene.shape_world_transform(shape), point)
        })
        .find_map(|shape| shape.id.clone())
}

fn hide_scene2d_selection_outline(world: &mut World) {
    set_node_visible(world, SCENE_2D_SELECTION_OUTLINE, false);
}

fn hide_scene2d_camera_marker(world: &mut World) {
    set_node_visible(world, SCENE_2D_CAMERA_MARKER, false);
}

fn clear_scene2d_markers(world: &mut World) {
    if let Some(mut lines) = world.get_resource_mut::<ignit_scene_editor::SceneScreenLines>() {
        lines.clear();
    }
}

fn update_scene2d_markers(world: &mut World, state: &EditorAppState) {
    let mut segments = Vec::new();
    if let Some(viewport) = viewport_rect(world)
        && let Some(document) = world.get_resource::<EditorShell>().and_then(|shell| {
            shell
                .active_document()?
                .as_any()
                .downcast_ref::<Scene2DEditorDocument>()
                .cloned()
        })
    {
        let scene = document.scene();
        let camera = scene2d_active_camera(world, &state.scene2d_view);
        let (width, height) = scene2d_viewport_size(viewport);
        let mut push = |a: [f32; 2], b: [f32; 2], color: [f32; 3]| {
            segments.push([
                a[0] / width,
                a[1] / height,
                b[0] / width,
                b[1] / height,
                color[0],
                color[1],
                color[2],
            ]);
        };
        for shape in &scene.shapes {
            let Some(physics) = &shape.physics else {
                continue;
            };
            let collider = physics.collider(shape);
            let color = if physics.sensor {
                [1.0, 0.72, 0.22]
            } else {
                [0.2, 0.85, 0.9]
            };
            let local_points: Vec<cgmath::Vector2<f32>> = match &collider.shape {
                ignit_2d::ColliderShape::Cuboid { half_extents } => vec![
                    cgmath::Vector2::new(-half_extents.x, -half_extents.y),
                    cgmath::Vector2::new(half_extents.x, -half_extents.y),
                    cgmath::Vector2::new(half_extents.x, half_extents.y),
                    cgmath::Vector2::new(-half_extents.x, half_extents.y),
                ],
                ignit_2d::ColliderShape::Ball { radius } => (0..24)
                    .map(|index| {
                        let angle = std::f32::consts::TAU * index as f32 / 24.0;
                        cgmath::Vector2::new(angle.cos() * radius, angle.sin() * radius)
                    })
                    .collect(),
                ignit_2d::ColliderShape::ConvexPolygon { points } => points.clone(),
            };
            let world_transform = Transform2D::from(scene.shape_world_transform(shape));
            let offset = collider.offset;
            let projected: Vec<[f32; 2]> = local_points
                .iter()
                .map(|point| {
                    let world = world_transform.transform_point(*point + offset);
                    let screen = camera.world_to_screen(
                        cgmath::Point2::new(world.x, world.y),
                        width,
                        height,
                    );
                    [screen.x, screen.y]
                })
                .collect();
            if projected.len() < 2 {
                continue;
            }
            for index in 0..projected.len() {
                push(
                    projected[index],
                    projected[(index + 1) % projected.len()],
                    color,
                );
            }
        }

        // Exact shape outlines for every selected object.
        let outline_color = [1.0, 0.56, 0.03];
        for id in document.selection().ids() {
            let Some(shape) = scene.shape(id) else {
                continue;
            };
            let world = Transform2D::from(scene.shape_world_transform(shape));
            let projected: Vec<[f32; 2]> = shape
                .vertices()
                .iter()
                .map(|vertex| {
                    let point = world.transform_point(cgmath::Vector2::new(
                        vertex.position[0],
                        vertex.position[1],
                    ));
                    let screen = camera.world_to_screen(
                        cgmath::Point2::new(point.x, point.y),
                        width,
                        height,
                    );
                    [screen.x, screen.y]
                })
                .collect();
            for index in 0..projected.len() {
                push(
                    projected[index],
                    projected[(index + 1) % projected.len()],
                    outline_color,
                );
            }
        }

        if let Some(geometry) =
            scene2d_gizmo_geometry(&document, &state.scene2d_view, &camera, viewport)
        {
            let active = state
                .scene2d_view
                .gizmo_drag
                .as_ref()
                .map(|drag| drag.handle)
                .or(state.scene2d_view.hover_handle);
            let highlight = [1.0, 1.0, 1.0];
            let x_color = if active == Some(Scene2DGizmoHandle::MoveX)
                || active == Some(Scene2DGizmoHandle::ScaleX)
            {
                highlight
            } else {
                [1.0, 0.35, 0.35]
            };
            let y_color = if active == Some(Scene2DGizmoHandle::MoveY)
                || active == Some(Scene2DGizmoHandle::ScaleY)
            {
                highlight
            } else {
                [0.35, 1.0, 0.45]
            };
            let center_color = if active == Some(Scene2DGizmoHandle::MoveCenter)
                || active == Some(Scene2DGizmoHandle::ScaleCenter)
            {
                highlight
            } else {
                [0.9, 0.9, 0.95]
            };
            let square = |center: [f32; 2], half: f32| -> ([f32; 2], [f32; 2]) {
                (
                    [center[0] - half, center[1] - half],
                    [center[0] + half, center[1] + half],
                )
            };
            match state.scene2d_view.tool {
                SceneTransformTool::Move => {
                    push(geometry.origin, geometry.x_end, x_color);
                    push(geometry.origin, geometry.y_end, y_color);
                    let (min, max) = square(geometry.origin, 7.0);
                    let corners = [
                        [min[0], min[1]],
                        [max[0], min[1]],
                        [max[0], max[1]],
                        [min[0], max[1]],
                    ];
                    for index in 0..4 {
                        push(corners[index], corners[(index + 1) % 4], center_color);
                    }
                }
                SceneTransformTool::Rotate => {
                    let radius = geometry.radius;
                    let color = if active == Some(Scene2DGizmoHandle::Rotate) {
                        highlight
                    } else {
                        outline_color
                    };
                    let points: Vec<[f32; 2]> = (0..32)
                        .map(|index| {
                            let angle = std::f32::consts::TAU * index as f32 / 32.0;
                            [
                                geometry.origin[0] + angle.cos() * radius,
                                geometry.origin[1] + angle.sin() * radius,
                            ]
                        })
                        .collect();
                    for index in 0..points.len() {
                        push(points[index], points[(index + 1) % points.len()], color);
                    }
                }
                SceneTransformTool::Scale => {
                    push(geometry.origin, geometry.x_end, x_color);
                    push(geometry.origin, geometry.y_end, y_color);
                    for (center, color) in [
                        (geometry.x_end, x_color),
                        (geometry.y_end, y_color),
                        (geometry.origin, center_color),
                    ] {
                        let (min, max) = square(center, 6.0);
                        let corners = [
                            [min[0], min[1]],
                            [max[0], min[1]],
                            [max[0], max[1]],
                            [min[0], max[1]],
                        ];
                        for index in 0..4 {
                            push(corners[index], corners[(index + 1) % 4], color);
                        }
                    }
                }
            }
        }
    }
    if let Some(mut lines) = world.get_resource_mut::<ignit_scene_editor::SceneScreenLines>() {
        lines.set(segments);
    } else {
        world.insert_resource(ignit_scene_editor::SceneScreenLines { segments });
    }
}

fn update_scene2d_camera_marker(world: &mut World, state: &EditorAppState) {
    if state.scene2d_view.camera_mode != Scene2DCameraMode::Editor {
        hide_scene2d_camera_marker(world);
        return;
    }
    let camera_selected = world.get_resource::<EditorShell>().is_some_and(|shell| {
        shell.selection().primary() == Some(ignit_scene_document::SCENE_2D_CAMERA_ID)
    });
    if !camera_selected {
        hide_scene2d_camera_marker(world);
        return;
    }
    let Some(viewport) = viewport_rect(world) else {
        hide_scene2d_camera_marker(world);
        return;
    };
    let eye = world.get_resource::<EditorShell>().and_then(|shell| {
        let document = shell.active_document()?;
        let document = document.as_any().downcast_ref::<Scene2DEditorDocument>()?;
        let camera = document.scene().camera.as_ref()?;
        Some(match &camera.projection {
            ignit_2d::Scene2DCameraProjection::Orthographic { eye, .. } => *eye,
            ignit_2d::Scene2DCameraProjection::Perspective { eye, .. } => [eye[0], eye[1]],
        })
    });
    let Some(eye) = eye else {
        hide_scene2d_camera_marker(world);
        return;
    };
    let camera = scene2d_camera(&state.scene2d_view);
    let (width, height) = scene2d_viewport_size(viewport);
    let screen = camera.world_to_screen(cgmath::Point2::new(eye[0], eye[1]), width, height);
    let x = viewport.x + screen.x - 7.0;
    let y = viewport.y + screen.y - 7.0;
    if x + 14.0 < viewport.x
        || y + 14.0 < viewport.y
        || x > viewport.x + viewport.width
        || y > viewport.y + viewport.height
    {
        hide_scene2d_camera_marker(world);
        return;
    }
    set_overlay_layout(world, SCENE_2D_CAMERA_MARKER, x, y, 14.0, 14.0);
    set_node_visible(world, SCENE_2D_CAMERA_MARKER, true);
}

fn update_scene2d_selection_outline(world: &mut World, state: &EditorAppState) {
    let Some(viewport) = viewport_rect(world) else {
        hide_scene2d_selection_outline(world);
        return;
    };
    let shape = {
        let shell = world.get_resource::<EditorShell>();
        shell.as_ref().and_then(|shell| {
            let selection = shell.selection().primary().map(str::to_string)?;
            shell
                .active_document()
                .and_then(|document| document.as_any().downcast_ref::<Scene2DEditorDocument>())
                .and_then(|document| document.scene().shape(&selection))
                .cloned()
        })
    };
    let Some(shape) = shape else {
        hide_scene2d_selection_outline(world);
        return;
    };
    let runtime = Shape2D::from_scene_2d(&shape);
    let world_transform = {
        let shell = world.get_resource::<EditorShell>();
        shell
            .as_ref()
            .and_then(|shell| {
                shell
                    .active_document()
                    .and_then(|document| document.as_any().downcast_ref::<Scene2DEditorDocument>())
                    .map(|document| document.scene().shape_world_transform(&shape))
            })
            .unwrap_or(shape.transform)
    };
    let transform = Transform2D::from(world_transform);
    let camera = scene2d_active_camera(world, &state.scene2d_view);
    let (width, height) = scene2d_viewport_size(viewport);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for vertex in runtime.vertices() {
        let world_point =
            transform.transform_point(cgmath::Vector2::new(vertex.position[0], vertex.position[1]));
        let screen = camera.world_to_screen(
            cgmath::Point2::new(world_point.x, world_point.y),
            width,
            height,
        );
        min_x = min_x.min(screen.x + viewport.x);
        max_x = max_x.max(screen.x + viewport.x);
        min_y = min_y.min(screen.y + viewport.y);
        max_y = max_y.max(screen.y + viewport.y);
    }
    let left = (min_x - 3.0).max(viewport.x);
    let top = (min_y - 3.0).max(viewport.y);
    let right = (max_x + 3.0).min(viewport.x + viewport.width);
    let bottom = (max_y + 3.0).min(viewport.y + viewport.height);
    if right <= left || bottom <= top {
        hide_scene2d_selection_outline(world);
        return;
    }
    set_overlay_layout(
        world,
        SCENE_2D_SELECTION_OUTLINE,
        left,
        top,
        right - left,
        bottom - top,
    );
    set_node_visible(world, SCENE_2D_SELECTION_OUTLINE, true);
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
            hide_scene2d_selection_outline(world);
            hide_scene2d_camera_marker(world);
            clear_scene2d_markers(world);
            if let Some((document, path)) = active_scene_layers_document(world) {
                sync_scene_layers(world, state, &document, path.as_deref());
            }
            let preview_revision = revision.rotate_left(20) ^ state.scene_layer_revision;
            let nested_2d = state
                .scene_layer_composed
                .as_ref()
                .and_then(|composed| composed.scene_2d.clone());
            if let Some(scene) = nested_2d {
                if preview_revision != state.scene2d_revision {
                    sync_scene_layer_2d_preview(world, state, &scene, preview_revision);
                }
                update_scene_layer_2d_overlay(world);
            } else {
                clear_scene2d_preview(world, state);
                clear_scene2d_overlay_viewport(world);
                hide_scene_layer_2d_outline(world);
            }
            if state.scene_view.revision() != preview_revision
                && let Some(scene) = state
                    .scene_layer_composed
                    .as_ref()
                    .and_then(|composed| composed.scene_3d.clone())
                    .or_else(|| active_scene(world))
            {
                state.scene_view.sync(world, &scene, preview_revision);
                if state.scene3d_physics_playing && physics_preview::host_body_count_3d(world) == 0
                {
                    physics_preview::reset_preview_3d(world, &state.scene_view, &scene, true);
                    state.scene3d_physics_revision = preview_revision;
                }
            }
            state.scene_view.activate_camera(world);
            state.scene_view.update_camera(world);
            state.scene_view.update_marker(world, SELECTION_MARKER);
            hide_ui_selection_outline(world);
            update_viewport_overlay(world, state, true);
        }
        CenterDocument::Scene2d { revision } => {
            set_floating_scene_visible(world, true);
            clear_ui_preview(world, state);
            clear_scene2d_overlay_viewport(world);
            hide_scene_layer_2d_outline(world);
            physics_preview::clear_preview_3d(world);
            state.scene3d_physics_playing = false;
            state.scene3d_physics_revision = u64::MAX;
            state.scene_view.hide_content(world);
            state.scene_view.hide_transform_gizmo(world);
            hide_marker(world);
            hide_ui_selection_outline(world);
            update_viewport_overlay(world, state, true);
            if let Some((document, path)) = active_scene_layers_document(world) {
                sync_scene_layers(world, state, &document, path.as_deref());
            }
            let preview_revision = revision.rotate_left(20) ^ state.scene_layer_revision;
            if preview_revision != state.scene2d_revision
                && let Some(scene) = state
                    .scene_layer_composed
                    .as_ref()
                    .and_then(|composed| composed.scene_2d.clone())
                    .or_else(|| {
                        active_scene2d_document(world)
                            .and_then(|document| document.as_scene_2d().cloned())
                    })
            {
                sync_scene2d_preview(world, state, &scene, preview_revision);
            } else {
                update_scene2d_camera(world, state);
            }
            update_scene2d_selection_outline(world, state);
            update_scene2d_camera_marker(world, state);
            update_scene2d_markers(world, state);
        }
        CenterDocument::Ui { revision } => {
            set_floating_scene_visible(world, false);
            clear_scene2d_preview(world, state);
            clear_scene2d_overlay_viewport(world);
            hide_scene_layer_2d_outline(world);
            clear_scene_layers(world, state);
            hide_scene2d_selection_outline(world);
            hide_scene2d_camera_marker(world);
            clear_scene2d_markers(world);
            physics_preview::clear_preview_3d(world);
            state.scene3d_physics_playing = false;
            state.scene3d_physics_revision = u64::MAX;
            state.scene_view.hide_content(world);
            state.scene_view.hide_transform_gizmo(world);
            hide_marker(world);
            update_viewport_overlay(world, state, false);
            if revision != state.ui_revision
                && state.ui_drag.is_none()
                && let Some(document) = active_ui(world)
            {
                sync_ui_preview(world, state, &document, revision);
            } else {
                apply_ui_views(world, state);
            }
            update_ui_selection_outline(world);
        }
        CenterDocument::None => {
            set_floating_scene_visible(world, false);
            clear_ui_preview(world, state);
            clear_scene2d_preview(world, state);
            clear_scene2d_overlay_viewport(world);
            hide_scene_layer_2d_outline(world);
            clear_scene_layers(world, state);
            hide_scene2d_camera_marker(world);
            clear_scene2d_markers(world);
            physics_preview::clear_preview_3d(world);
            state.scene3d_physics_playing = false;
            state.scene3d_physics_revision = u64::MAX;
            state.scene_view.clear(world);
            state.scene_view.hide_transform_gizmo(world);
            hide_marker(world);
            hide_ui_selection_outline(world);
            hide_scene2d_selection_outline(world);
            update_viewport_overlay(world, state, false);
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
    let window_scale = world
        .get_resource::<WindowScaleFactor>()
        .map(|scale| scale.0 as f32)
        .unwrap_or(1.0)
        .max(0.01);
    let mut view = canvas::preview_view(viewport, &preview, window_scale);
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

fn update_ui_selection_outline(world: &mut World) {
    let selection = world
        .get_resource::<EditorShell>()
        .and_then(|shell| shell.selection().primary().map(str::to_string));
    let Some(selection) = selection else {
        hide_ui_selection_outline(world);
        return;
    };
    let Some(rect) = canvas::preview_rect(world, &selection) else {
        hide_ui_selection_outline(world);
        return;
    };
    let zoom = world
        .get_resource::<EditorShell>()
        .map(|shell| shell.preview().zoom.max(0.05))
        .unwrap_or(1.0);
    let rect = UiRect::new(
        rect.x * zoom,
        rect.y * zoom,
        rect.width * zoom,
        rect.height * zoom,
    );
    set_overlay_layout(
        world,
        UI_SELECTION_OUTLINE,
        rect.x,
        rect.y,
        rect.width.max(1.0),
        rect.height.max(1.0),
    );
    set_node_visible(world, UI_SELECTION_OUTLINE, true);
}

fn hide_ui_selection_outline(world: &mut World) {
    set_node_visible(world, UI_SELECTION_OUTLINE, false);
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
            let mut filtered = input.clone();
            if !state.scene_view.is_transforming()
                && pointer_over_transform_overlay(world, input.pointer)
            {
                filtered.primary_down = false;
                filtered.primary_pressed = false;
                filtered.primary_released = false;
                filtered.secondary_down = false;
                filtered.secondary_pressed = false;
                filtered.secondary_released = false;
                filtered.wheel = UiPoint::ZERO;
            }
            if let Some(pick) = state.scene_view.handle_input(world, &filtered) {
                state.inspector_signature.clear();
                state.preview_selected_material = 0;
                state.status = match pick {
                    ViewportPick::Entity(id) => {
                        let nested_source = state
                            .scene_layer_composed
                            .as_ref()
                            .and_then(|composed| composed.source_for(&id).cloned())
                            .filter(|_| {
                                world
                                    .get_resource::<EditorShell>()
                                    .and_then(|shell| {
                                        let document = shell.active_document()?;
                                        let document = document
                                            .as_any()
                                            .downcast_ref::<SceneEditorDocument>()?;
                                        Some(
                                            !document.scene().entities.iter().any(|entity| {
                                                entity.id.as_deref() == Some(id.as_str())
                                            }) && !document.scene().models.iter().any(|model| {
                                                model.id.as_deref() == Some(id.as_str())
                                            }),
                                        )
                                    })
                                    .unwrap_or(false)
                            });
                        if let Some(source) = nested_source {
                            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                                shell.commit_pending("Select");
                                shell.select_one(source.layer_selection_id.clone());
                            }
                            let plain_click = input.modifiers.is_empty();
                            let now = Instant::now();
                            let double_click = plain_click
                                && state
                                    .last_viewport_click
                                    .as_ref()
                                    .is_some_and(|(last, at)| {
                                        last == &id
                                            && now.duration_since(*at) <= Duration::from_millis(350)
                                    });
                            if plain_click {
                                state.last_viewport_click = Some((id.clone(), now));
                            }
                            if double_click {
                                let target = resolved_layer_document_path(world, &source.path);
                                match open_document_from_path(world, state, &target) {
                                    Ok(_) => format!("Opened layer {}", source.path),
                                    Err(error) => error,
                                }
                            } else {
                                format!(
                                    "Layer {} (open {} to edit)",
                                    source.layer_selection_id, source.path
                                )
                            }
                        } else {
                            state.outliner_anchor = Some(id.clone());
                            if state.scene_view.isolated().is_some() {
                                state.scene_view.set_isolated(Some(id.clone()));
                            }
                            let plain_click = input.modifiers.is_empty();
                            let now = Instant::now();
                            let double_click = plain_click
                                && state
                                    .last_viewport_click
                                    .as_ref()
                                    .is_some_and(|(last, at)| {
                                        last == &id
                                            && now.duration_since(*at) <= Duration::from_millis(350)
                                    });
                            if plain_click {
                                state.last_viewport_click = Some((id.clone(), now));
                            }
                            let count = world
                                .get_resource::<EditorShell>()
                                .map(|shell| shell.selection().len())
                                .unwrap_or(1);
                            if double_click && state.scene_view.focus_selection(world) {
                                format!("Focused {id}")
                            } else if count > 1 {
                                format!("Selected {count} objects ({id})")
                            } else {
                                format!("Selected {id}")
                            }
                        }
                    }
                    ViewportPick::Empty => {
                        state.last_viewport_click = None;
                        state.outliner_anchor = None;
                        "Cleared selection".to_string()
                    }
                };
            }
            if state.scene_view.mode != mode {
                state.status = camera_mode_status(&state.scene_view);
            }
        }
        CenterDocument::Scene2d { .. } => handle_scene2d_input(world, state, input),
        CenterDocument::Ui { .. } => handle_ui_input(world, state, input),
        CenterDocument::None => {}
    }
}

fn handle_scene2d_input(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    let Some(viewport) = viewport_rect(world) else {
        state.scene2d_view.pan = None;
        state.scene2d_view.drag = None;
        state.scene2d_view.gizmo_drag = None;
        return;
    };
    if pointer_over_transform_overlay(world, input.pointer)
        || ignit_ui::window_at(world, input.pointer).is_some()
    {
        if input.primary_released || input.secondary_released {
            state.scene2d_view.pan = None;
            state.scene2d_view.drag = None;
            state.scene2d_view.gizmo_drag = None;
        }
        return;
    }
    if !viewport.contains(input.pointer) {
        if input.primary_released || input.secondary_released {
            state.scene2d_view.pan = None;
            state.scene2d_view.drag = None;
            state.scene2d_view.gizmo_drag = None;
        }
        return;
    }
    let pointer_local = [input.pointer.x - viewport.x, input.pointer.y - viewport.y];
    if state.scene2d_view.camera_mode == Scene2DCameraMode::Editor {
        if input.wheel.y.abs() > 0.01 {
            let factor = if input.wheel.y > 0.0 { 1.0 / 1.1 } else { 1.1 };
            let (width, height) = scene2d_viewport_size(viewport);
            let local = cgmath::Point2::new(pointer_local[0], pointer_local[1]);
            let before = scene2d_camera(&state.scene2d_view).screen_to_world(local, width, height);
            let zoom = (state.scene2d_view.zoom * factor).clamp(1.0, 10_000.0);
            let mut next = state.scene2d_view.clone();
            next.zoom = zoom;
            let after = scene2d_camera(&next).screen_to_world(local, width, height);
            next.eye[0] += before.x - after.x;
            next.eye[1] += before.y - after.y;
            state.scene2d_view.eye = next.eye;
            state.scene2d_view.zoom = next.zoom;
            update_scene2d_camera(world, state);
            update_scene2d_camera_marker(world, state);
        }
        let pan_button = input.secondary_pressed || (input.primary_pressed && input.modifiers.alt);
        if pan_button {
            state.scene2d_view.pan = Some(input.pointer);
            state.scene2d_view.drag = None;
            state.scene2d_view.gizmo_drag = None;
        }
        if let Some(origin) = state.scene2d_view.pan {
            let panning = input.secondary_down || (input.primary_down && input.modifiers.alt);
            if panning {
                let dx = input.pointer.x - origin.x;
                let dy = input.pointer.y - origin.y;
                if dx != 0.0 || dy != 0.0 {
                    let zoom = state.scene2d_view.zoom.max(1.0);
                    state.scene2d_view.eye[0] -= dx / zoom;
                    state.scene2d_view.eye[1] += dy / zoom;
                    state.scene2d_view.pan = Some(input.pointer);
                    update_scene2d_camera(world, state);
                    update_scene2d_camera_marker(world, state);
                }
            } else {
                state.scene2d_view.pan = None;
            }
        }
    } else {
        state.scene2d_view.pan = None;
    }

    let camera = scene2d_active_camera(world, &state.scene2d_view);
    if state.scene2d_view.modal.is_some() {
        scene2d_apply_modal_now(world, state, input);
    }
    if state.scene2d_view.gizmo_drag.is_none() && state.scene2d_view.modal.is_none() {
        let hover = world
            .get_resource::<EditorShell>()
            .and_then(|shell| {
                shell
                    .active_document()?
                    .as_any()
                    .downcast_ref::<Scene2DEditorDocument>()
                    .cloned()
            })
            .and_then(|document| {
                scene2d_gizmo_hit(
                    &document,
                    &state.scene2d_view,
                    &camera,
                    viewport,
                    pointer_local,
                )
            });
        state.scene2d_view.hover_handle = hover;
    }

    if input.primary_pressed
        && !input.modifiers.alt
        && state.scene2d_view.modal.is_none()
        && state.scene2d_view.gizmo_drag.is_none()
    {
        let (width, height) = scene2d_viewport_size(viewport);
        let world_point = camera.screen_to_world(
            cgmath::Point2::new(pointer_local[0], pointer_local[1]),
            width,
            height,
        );
        let current_world = [world_point.x, world_point.y];
        let gizmo_hit = world
            .get_resource::<EditorShell>()
            .and_then(|shell| {
                shell
                    .active_document()?
                    .as_any()
                    .downcast_ref::<Scene2DEditorDocument>()
                    .cloned()
            })
            .and_then(|document| {
                let handle = scene2d_gizmo_hit(
                    &document,
                    &state.scene2d_view,
                    &camera,
                    viewport,
                    pointer_local,
                )?;
                let base_transforms = document.selected_world_transforms();
                let primary = scene2d_primary_world(&document)?;
                Some((
                    handle,
                    base_transforms,
                    [primary.1.position[0], primary.1.position[1]],
                ))
            });
        if let Some((handle, base_transforms, pivot)) = gizmo_hit {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.begin_edit();
            }
            state.scene2d_view.gizmo_drag = Some(Scene2DGizmoDrag {
                handle,
                start_world: current_world,
                pivot,
                base_transforms,
            });
            state.scene2d_view.drag = None;
        } else {
            let point = cgmath::Point2::new(current_world[0], current_world[1]);
            let picked = {
                let isolated = state.scene2d_view.isolated.as_deref();
                let composed_scene = state
                    .scene_layer_composed
                    .as_ref()
                    .and_then(|composed| composed.scene_2d.clone());
                let shell = world.get_resource::<EditorShell>();
                let document = shell
                    .as_ref()
                    .and_then(|shell| shell.active_document())
                    .and_then(|document| document.as_any().downcast_ref::<Scene2DEditorDocument>());
                document.and_then(|document| {
                    let scene = composed_scene.unwrap_or_else(|| document.scene().clone());
                    pick_scene2d_shape(&scene, point, isolated)
                })
            };
            if let Some(id) = picked {
                let nested_source = state
                    .scene_layer_composed
                    .as_ref()
                    .and_then(|composed| composed.source_for(&id).cloned())
                    .filter(|_| {
                        world
                            .get_resource::<EditorShell>()
                            .and_then(|shell| {
                                shell
                                    .active_document()?
                                    .as_any()
                                    .downcast_ref::<Scene2DEditorDocument>()
                                    .map(|document| document.scene().shape(&id).is_none())
                            })
                            .unwrap_or(false)
                    });
                if let Some(source) = nested_source {
                    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                        shell.commit_pending("Select");
                        shell.select_one(source.layer_selection_id.clone());
                    }
                    let plain_click = input.modifiers.is_empty();
                    let now = Instant::now();
                    let double_click = plain_click
                        && state
                            .last_viewport_click
                            .as_ref()
                            .is_some_and(|(last, at)| {
                                last == &id && now.duration_since(*at) <= Duration::from_millis(350)
                            });
                    if plain_click {
                        state.last_viewport_click = Some((id.clone(), now));
                    }
                    state.status = if double_click {
                        let target = resolved_layer_document_path(world, &source.path);
                        match open_document_from_path(world, state, &target) {
                            Ok(_) => format!("Opened layer {}", source.path),
                            Err(error) => error,
                        }
                    } else {
                        format!(
                            "Layer {} (open {} to edit)",
                            source.layer_selection_id, source.path
                        )
                    };
                    state.scene2d_view.drag = None;
                    state.scene2d_view.gizmo_drag = None;
                } else {
                    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                        shell.commit_pending("Select");
                        let ctrl = input.modifiers.ctrl || input.modifiers.super_key;
                        if ctrl {
                            let mut selection = shell.selection();
                            selection.toggle(id.clone());
                            shell.select(selection);
                        } else if input.modifiers.shift {
                            let mut selection = shell.selection();
                            selection.set_primary(Some(id.clone()));
                            shell.select(selection);
                        } else {
                            shell.select_one(id.clone());
                        }
                        shell.begin_edit();
                    }
                    state.status = format!("Selected {id}");
                    let base_transforms = world
                        .get_resource::<EditorShell>()
                        .and_then(|shell| {
                            shell
                                .active_document()?
                                .as_any()
                                .downcast_ref::<Scene2DEditorDocument>()
                                .map(Scene2DEditorDocument::selected_world_transforms)
                        })
                        .unwrap_or_default();
                    state.scene2d_view.drag = Some(Scene2DDrag {
                        id,
                        pointer_world: current_world,
                        base_transforms,
                    });
                    state.scene2d_view.gizmo_drag = None;
                }
            } else {
                if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                    shell.commit_pending("Select");
                    shell.select(Selection::none());
                }
                state.status = "Cleared selection".to_string();
                state.scene2d_view.drag = None;
                state.scene2d_view.gizmo_drag = None;
            }
            state.inspector_signature.clear();
        }
    }
    if let Some(drag) = state.scene2d_view.gizmo_drag.clone()
        && input.primary_down
    {
        let (width, height) = scene2d_viewport_size(viewport);
        let world_point = camera.screen_to_world(
            cgmath::Point2::new(pointer_local[0], pointer_local[1]),
            width,
            height,
        );
        let result = world
            .get_resource_mut::<EditorShell>()
            .and_then(|mut shell| {
                let document = shell
                    .active_document_mut()?
                    .as_any_mut()
                    .downcast_mut::<Scene2DEditorDocument>()?;
                Some(scene2d_apply_transform_delta(
                    document,
                    &drag.base_transforms,
                    drag.handle,
                    drag.start_world,
                    [world_point.x, world_point.y],
                    drag.pivot,
                    input.modifiers.ctrl,
                ))
            })
            .unwrap_or(Ok(()));
        if let Err(error) = result {
            state.status = error;
        }
    }
    if let Some(drag) = state.scene2d_view.drag.clone()
        && input.primary_down
        && state.scene2d_view.gizmo_drag.is_none()
    {
        let (width, height) = scene2d_viewport_size(viewport);
        let world_point = camera.screen_to_world(
            cgmath::Point2::new(pointer_local[0], pointer_local[1]),
            width,
            height,
        );
        let mut delta = [
            world_point.x - drag.pointer_world[0],
            world_point.y - drag.pointer_world[1],
        ];
        delta[0] = snap_value(delta[0], 0.25, input.modifiers.ctrl);
        delta[1] = snap_value(delta[1], 0.25, input.modifiers.ctrl);
        let targets: Vec<(String, ignit_2d::Scene2DTransform)> = drag
            .base_transforms
            .iter()
            .map(|(id, transform)| {
                let mut next = *transform;
                next.position[0] += delta[0];
                next.position[1] += delta[1];
                (id.clone(), next)
            })
            .collect();
        let result = world
            .get_resource_mut::<EditorShell>()
            .and_then(|mut shell| {
                let document = shell
                    .active_document_mut()?
                    .as_any_mut()
                    .downcast_mut::<Scene2DEditorDocument>()?;
                Some(document.apply_selected_world_transforms(&targets))
            })
            .unwrap_or(Ok(()));
        if let Err(error) = result {
            state.status = error;
        }
    }
    if input.primary_released {
        if let Some(drag) = state.scene2d_view.gizmo_drag.take() {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.commit_pending("Transform 2D selection");
            }
            state.status = format!("Transformed {:?}", drag.handle);
            state.inspector_signature.clear();
        }
        if let Some(drag) = state.scene2d_view.drag.take() {
            if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                shell.commit_pending("Move 2D selection");
            }
            state.status = format!("Moved {}", drag.id);
            state.inspector_signature.clear();
        }
        state.scene2d_view.pan = None;
    }
    if input.secondary_released && !input.modifiers.alt {
        state.scene2d_view.pan = None;
    }
}

fn pointer_over_transform_overlay(world: &World, pointer: UiPoint) -> bool {
    if color_picker::contains_pointer(world, COLOR_PICKER_PREFIX, pointer) {
        return true;
    }
    let Some(hit) = ignit_ui::hit_test(world, pointer) else {
        return false;
    };
    let id = hit.id.as_str();
    if id == TRANSFORM_TOOLBAR
        || id == ORIENTATION_TOOLBAR
        || id == PHYSICS_TOOLBAR
        || id == TRANSFORM_HUD
        || id == VIEWPORT_TABS
        || id.starts_with(ORIENTATION_BUTTON_PREFIX)
        || id.starts_with("editor_app_tool_")
    {
        return true;
    }
    [
        OBJECT_SETTINGS,
        TRANSFORM_TOOLBAR,
        ORIENTATION_TOOLBAR,
        PHYSICS_TOOLBAR,
        TRANSFORM_HUD,
        VIEWPORT_TABS,
    ]
    .iter()
    .any(|id| {
        ui_entity(world, id).is_some_and(|overlay| ui_ancestor_or_self(world, overlay, hit.entity))
    })
}

/// Status line describing the active viewport camera mode.
fn camera_mode_status(view: &SceneViewport) -> String {
    if view.is_flying() {
        "Free-flight camera · WASD/QE move · Shift boost · G or Esc to orbit".to_string()
    } else {
        "Orbit camera · G for free-flight".to_string()
    }
}

fn pointer_over_ui_tabs(world: &World, pointer: UiPoint) -> bool {
    let Some(tabs) = ui_entity(world, VIEWPORT_TABS) else {
        return false;
    };
    let Some(hit) = ignit_ui::hit_test(world, pointer) else {
        return false;
    };
    ui_ancestor_or_self(world, tabs, hit.entity)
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
    if ignit_ui::window_at(world, input.pointer).is_some()
        || pointer_over_ui_tabs(world, input.pointer)
    {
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
    let logical = UiPoint::new(input.pointer.x / zoom, input.pointer.y / zoom);
    let resizing =
        matches!(state.ui_drag.as_ref(), Some(CanvasDrag::Resize { .. })) && input.primary_down;
    let over_grip = viewport.contains(input.pointer)
        && ignit_ui::window_at(world, input.pointer).is_none()
        && world
            .get_resource::<EditorShell>()
            .and_then(|shell| {
                let document = shell
                    .active_document()?
                    .as_any()
                    .downcast_ref::<UiEditorDocument>()?;
                let id = canvas::hit_test_document(world, document.document(), logical)?;
                canvas::preview_rect(world, &id)
                    .filter(|rect| canvas::near_resize_grip(*rect, logical))
                    .map(|_| id)
            })
            .is_some();
    if resizing || over_grip {
        set_ui_canvas_resize_cursor(world);
    }
    if input.wheel.y.abs() > 0.01 {
        // Positive wheel is scroll-down; scrolling down zooms out.
        let factor = if input.wheel.y > 0.0 { 1.0 / 1.1 } else { 1.1 };
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.preview_mut().set_zoom(preview.zoom * factor);
        }
        return;
    }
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

fn set_ui_canvas_resize_cursor(world: &mut World) {
    if let Some(mut capture) = world.get_resource_mut::<InputCapture>() {
        capture.cursor = Some(CursorIcon::ResizeNwSe);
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

fn edit_scene_document_live(
    world: &mut World,
    edit: impl FnOnce(&mut SceneEditorDocument) -> Result<(), String>,
) -> Result<(), String> {
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return Err("editor shell missing".to_string());
    };
    shell.begin_edit();
    let result = shell
        .active_document_mut()
        .ok_or_else(|| "no active document".to_string())
        .and_then(|document| {
            let scene = document
                .as_any_mut()
                .downcast_mut::<SceneEditorDocument>()
                .ok_or_else(|| "active document is not a scene".to_string())?;
            edit(scene)
        });
    if result.is_err() {
        shell.cancel_edit();
    }
    result
}

fn selected_model_snapshot(world: &World) -> Option<ignit_procgeo::scene::SceneModel> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    document.selected_model_entry().cloned()
}

#[derive(Clone)]
struct SelectedProcEntity {
    id: String,
    label: String,
    material_name: String,
    base_material: Option<SceneMaterial>,
    material_override: Option<PbrMaterialOverride>,
}

fn selected_proc_entity(world: &World) -> Option<SelectedProcEntity> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell
        .active_document()?
        .as_any()
        .downcast_ref::<SceneEditorDocument>()?;
    let entity = document.selected_entity_entry()?;
    let id = entity
        .id
        .clone()
        .unwrap_or_else(|| format!("entity_{}", document.selected_entity().unwrap_or(0)));
    let label = entity
        .label
        .clone()
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| id.clone());
    Some(SelectedProcEntity {
        id,
        label,
        material_name: entity.material.clone(),
        base_material: document.scene().materials.get(&entity.material).cloned(),
        material_override: entity.material_override.clone(),
    })
}

fn inspect_proc_entity_preview(entity: &SelectedProcEntity) -> ModelPreviewData {
    let base = entity
        .base_material
        .clone()
        .unwrap_or(SceneMaterial::Color {
            albedo: [0.5, 0.5, 0.5, 1.0],
            metallic: 0.0,
            roughness: 0.5,
        });
    let shader = base.into_material_shader();
    let mut preview = inspect_material_preview(0, 0, shader.as_ref());
    preview.name = Some(entity.material_name.clone());
    ModelPreviewData {
        path: format!("{} · material {}", entity.id, entity.material_name),
        parts: Vec::new(),
        vertex_count: 0,
        triangle_count: 0,
        materials: vec![preview],
        bounds_min: [0.0; 3],
        bounds_max: [0.0; 3],
        errors: Vec::new(),
    }
}

fn selected_material_overrides(
    world: &World,
) -> Vec<ignit_procgeo::scene::SceneModelMaterialOverride> {
    if let Some(model) = selected_model_snapshot(world) {
        return model.material_overrides;
    }
    selected_proc_entity(world)
        .and_then(|entity| entity.material_override)
        .map(|material| {
            vec![ignit_procgeo::scene::SceneModelMaterialOverride {
                part: 0,
                slot: 0,
                material,
            }]
        })
        .unwrap_or_default()
}

fn preview_embedded_key(
    data: &ModelPreviewData,
    part: usize,
    slot: usize,
    channel: &str,
) -> String {
    format!("embed:{}:{}:{}:{}", data.path, part, slot, channel)
}

fn sync_preview_embedded_textures(world: &mut World, data: Option<&ModelPreviewData>) {
    let mut textures = HashMap::new();
    if let Some(existing) = world.get_resource::<UiEmbeddedTextures>() {
        for (key, texture) in &existing.0 {
            if key.starts_with(PROJECT_THUMBNAIL_EMBED_PREFIX)
                || key == color_picker::WHEEL_TEXTURE_KEY
                || key == PHYSICS_ICON_TEXTURE_KEY
            {
                textures.insert(key.clone(), texture.clone());
            }
        }
    }
    if let Some(data) = data {
        for material in &data.materials {
            for (channel, preview) in &material.embedded_textures {
                textures.insert(
                    preview_embedded_key(data, material.part, material.slot, channel),
                    UiEmbeddedTexture {
                        width: preview.width,
                        height: preview.height,
                        pixels: preview.pixels.clone(),
                    },
                );
            }
        }
    }
    world.insert_resource(UiEmbeddedTextures(textures));
}

fn set_model_only_preview_controls_visible(world: &mut World, visible: bool) {
    for id in [
        "editor_app_preview_adjust_header",
        "editor_app_preview_adjust_position_row",
        "editor_app_preview_adjust_rotation_row",
        "editor_app_preview_target_row",
        "editor_app_preview_adjust_buttons",
        "editor_app_preview_scene_header",
        "editor_app_preview_scene_buttons",
    ] {
        set_node_visible(world, id, visible);
    }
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

fn srgb_to_linear_f32(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_f32(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn parse_hex_linear(raw: &str) -> Option<[f32; 4]> {
    let color = chrome::parse_hex(raw)?;
    Some([
        srgb_to_linear_f32(color[0]),
        srgb_to_linear_f32(color[1]),
        srgb_to_linear_f32(color[2]),
        color[3],
    ])
}

fn format_hex_linear(color: [f32; 4]) -> String {
    chrome::format_hex([
        linear_to_srgb_f32(color[0]),
        linear_to_srgb_f32(color[1]),
        linear_to_srgb_f32(color[2]),
        color[3],
    ])
}

fn quaternion_to_euler_degrees(rotation: [f32; 4]) -> [f32; 3] {
    let [w, x, y, z] = rotation;
    let sinr_cosp = 2.0 * (w * x + y * z);
    let cosr_cosp = 1.0 - 2.0 * (x * x + y * y);
    let roll = sinr_cosp.atan2(cosr_cosp);
    let sinp = 2.0 * (w * y - z * x);
    let pitch = if sinp.abs() >= 1.0 {
        sinp.signum() * std::f32::consts::FRAC_PI_2
    } else {
        sinp.asin()
    };
    let siny_cosp = 2.0 * (w * z + x * y);
    let cosy_cosp = 1.0 - 2.0 * (y * y + z * z);
    let yaw = siny_cosp.atan2(cosy_cosp);
    [roll.to_degrees(), pitch.to_degrees(), yaw.to_degrees()]
}

fn euler_degrees_to_quaternion(euler: [f32; 3]) -> [f32; 4] {
    let [x, y, z] = euler.map(f32::to_radians);
    let (sx, cx) = (x * 0.5).sin_cos();
    let (sy, cy) = (y * 0.5).sin_cos();
    let (sz, cz) = (z * 0.5).sin_cos();
    [
        cx * cy * cz + sx * sy * sz,
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
    ]
}

fn refresh_preview_assets(state: &mut EditorAppState) {
    let index = match ignit_file_manager::FileManager::global() {
        Ok(manager) => ProjectAssetIndex::scan(manager),
        Err(error) => ProjectAssetIndex::with_error(error.to_string()),
    };
    state.project_assets = Arc::new(index);
    sync_preview_lists_from_index(state);
    state.preview_assets_loaded = true;
}

fn refresh_project_assets_if_stale(state: &mut EditorAppState) {
    let Ok(manager) = ignit_file_manager::FileManager::global() else {
        return;
    };
    let changed = {
        let index = Arc::make_mut(&mut state.project_assets);
        index.refresh_if_stale(manager, Instant::now(), PROJECT_ASSET_REFRESH_INTERVAL)
    };
    if changed {
        sync_preview_lists_from_index(state);
    }
}

fn refresh_project_assets_manual(state: &mut EditorAppState) -> usize {
    let index = match ignit_file_manager::FileManager::global() {
        Ok(manager) => ProjectAssetIndex::scan(manager),
        Err(error) => ProjectAssetIndex::with_error(error.to_string()),
    };
    let count = index.entries().len();
    state.project_assets = Arc::new(index);
    sync_preview_lists_from_index(state);
    count
}

fn sync_preview_lists_from_index(state: &mut EditorAppState) {
    let index = Arc::clone(&state.project_assets);
    state.preview_import_assets = index.entries_of_kind(AssetKind::Model);
    state.preview_texture_assets = index.entries_of_kind(AssetKind::Texture);
    if state.preview_import_index >= state.preview_import_assets.len() {
        state.preview_import_index = 0;
    }
    if state
        .project_selected
        .as_deref()
        .is_some_and(|selected| !index.path_exists(selected))
    {
        state.project_selected = None;
    }
    state.preview_import_assets_signature.clear();
    state.project_items_signature.clear();
    state.project_breadcrumbs_signature.clear();
}

fn field_is_focused(world: &World, id: &str) -> bool {
    let Some(entity) = ui_entity(world, id) else {
        return false;
    };
    world
        .get_resource::<ignit_ui::UiFocusState>()
        .is_some_and(|focus| focus.is_focused(entity))
}

fn set_text_field_if_unfocused(world: &mut World, id: &str, value: &str) {
    if !field_is_focused(world, id) {
        set_text_field_value(world, id, value);
    }
}

fn set_dropdown_state(world: &mut World, id: &str, options: Vec<String>, selected: usize) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let selected = selected.min(options.len().saturating_sub(1));
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>() {
        let store = store.get_mut_store();
        if let Some(widget) = store.get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::Dropdown {
                options: current_options,
                selected: current_selected,
                ..
            } = &mut widget.spec
            && (*current_options != options || *current_selected != selected)
        {
            *current_options = options;
            *current_selected = selected;
            changed = true;
        }
    }
    if changed {
        mark_ui_dirty(world, entity, UiDirty::LAYOUT | UiDirty::PAINT);
    }
}

fn set_dropdown_extras(
    world: &mut World,
    id: &str,
    popup_width: Option<f32>,
    images: Vec<Option<String>>,
    header_labels: Vec<Option<String>>,
    show_header_image: bool,
) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let extras = UiDropdownExtras {
        popup_width,
        images,
        header_labels,
        show_header_image,
    };
    let current = world
        .get_component_store::<UiDropdownExtras>()
        .and_then(|store| store.get_component(entity.index).cloned());
    if current.as_ref() != Some(&extras) {
        let _ = world.attach_component(&entity, extras);
        mark_ui_dirty(world, entity, UiDirty::PAINT);
    }
}

fn inherited_texture_label(texture: Option<&PbrTextureInfo>) -> String {
    match texture {
        Some(PbrTextureInfo::File { path, linear }) => format!(
            "(Inherited: {path}{})",
            if *linear { " · linear" } else { "" }
        ),
        Some(PbrTextureInfo::Embedded { width, height }) => {
            format!("(Inherited: embedded {width}×{height})")
        }
        None => "(Inherited: none)".to_string(),
    }
}

fn texture_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn inherited_header_label(texture: Option<&PbrTextureInfo>) -> String {
    match texture {
        Some(PbrTextureInfo::File { path, .. }) => texture_file_name(path),
        Some(PbrTextureInfo::Embedded { .. }) => "(Inherited embedded)".to_string(),
        None => "(Inherited: none)".to_string(),
    }
}

fn dropdown_popup_width(options: &[String], images: &[Option<String>], header_width: f32) -> f32 {
    let widest = options
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let thumb = if images.get(index).and_then(Option::as_ref).is_some() {
                5
            } else {
                0
            };
            option.chars().count() as f32 + thumb as f32
        })
        .fold(0.0_f32, f32::max);
    (24.0 + widest * 7.1).clamp(header_width, 460.0)
}

fn model_texture_files(snapshot: &PbrMaterialSnapshot) -> Vec<String> {
    let mut paths = Vec::new();
    for texture in [
        snapshot.base_color_texture.as_ref(),
        snapshot.metallic_texture.as_ref(),
        snapshot.normal_texture.as_ref(),
        snapshot.occlusion_texture.as_ref(),
        snapshot.emissive_texture.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if let PbrTextureInfo::File { path, .. } = texture
            && !paths.contains(path)
        {
            paths.push(path.clone());
        }
    }
    paths.sort();
    paths
}

fn merged_texture_assets(state: &EditorAppState, model_textures: &[String]) -> Vec<String> {
    let mut options = state.preview_texture_assets.clone();
    for path in model_textures {
        if !options.contains(path) {
            options.push(path.clone());
        }
    }
    options.sort();
    options.dedup();
    options
}

struct TextureOptions {
    labels: Vec<String>,
    selected: usize,
    images: Vec<Option<String>>,
    header_labels: Vec<Option<String>>,
}

fn texture_options(
    state: &EditorAppState,
    current: Option<&str>,
    inherited: Option<&PbrTextureInfo>,
    model_textures: &[String],
    embedded_key: Option<&str>,
    first_label: Option<&str>,
) -> TextureOptions {
    let inherited_image = match inherited {
        Some(PbrTextureInfo::File { path, .. }) => Some(format!("asset:{path}")),
        Some(PbrTextureInfo::Embedded { .. }) => embedded_key.map(str::to_string),
        None => None,
    };
    let first_header = first_label
        .map(str::to_string)
        .unwrap_or_else(|| inherited_header_label(inherited));
    let mut options = vec![
        first_label
            .map(str::to_string)
            .unwrap_or_else(|| inherited_texture_label(inherited)),
    ];
    let mut images = vec![inherited_image];
    let mut header_labels = vec![Some(first_header)];
    for path in merged_texture_assets(state, model_textures) {
        options.push(path.clone());
        images.push(Some(format!("asset:{path}")));
        header_labels.push(Some(texture_file_name(&path)));
    }
    if let Some(path) = current
        && !options.iter().any(|option| option == path)
    {
        options.push(path.to_string());
        images.push(Some(format!("asset:{path}")));
        header_labels.push(Some(texture_file_name(path)));
    }
    let selected = current
        .and_then(|path| options.iter().position(|option| option == path))
        .unwrap_or(0);
    TextureOptions {
        labels: options,
        selected,
        images,
        header_labels,
    }
}

fn texture_from_index(
    state: &EditorAppState,
    snapshot: &PbrMaterialSnapshot,
    raw: &str,
) -> Option<String> {
    let index = raw.trim().parse::<usize>().ok()?;
    if index == 0 {
        None
    } else {
        merged_texture_assets(state, &model_texture_files(snapshot))
            .get(index - 1)
            .cloned()
    }
}

fn update_channel_texture_preview(
    world: &mut World,
    prefix: &str,
    key: &str,
    mode: PbrChannelMode,
    current: Option<&str>,
    inherited: Option<&PbrTextureInfo>,
    embedded_key: Option<&str>,
) {
    let id = format!("{prefix}{key}_preview");
    let Some(entity) = ui_entity(world, &id) else {
        return;
    };
    let texture_key = if mode == PbrChannelMode::Texture {
        if let Some(current) = current {
            Some(format!("asset:{current}"))
        } else {
            match inherited {
                Some(PbrTextureInfo::File { path, .. }) => Some(format!("asset:{path}")),
                Some(PbrTextureInfo::Embedded { .. }) => embedded_key.map(str::to_string),
                None => None,
            }
        }
    } else {
        None
    };
    if let Some(texture_key) = texture_key {
        let current_texture = world.get_component_store::<UiImage>().and_then(|store| {
            store
                .get_component(entity.index)
                .map(|image| image.texture.clone())
        });
        if current_texture.as_deref() != Some(texture_key.as_str()) {
            let _ = world.attach_component(&entity, UiImage::new(texture_key));
        }
        set_node_visible(world, &id, true);
    } else {
        let has_existing = world
            .get_component_store::<UiImage>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|image| !image.texture.is_empty())
            })
            .unwrap_or(false);
        if has_existing {
            let _ = world.attach_component(&entity, UiImage::new(""));
        }
        set_node_visible(world, &id, false);
    }
}

fn ui_ancestor_or_self(world: &World, ancestor: Entity, node: Entity) -> bool {
    let Some(nodes) = world.get_component_store::<ignit_ui::UiNode>() else {
        return false;
    };
    let mut current = Some(node);
    while let Some(entity) = current {
        if entity == ancestor {
            return true;
        }
        current = nodes
            .get_component(entity.index)
            .and_then(|node| node.parent);
    }
    false
}

fn update_preview_channel_zoom(world: &mut World) {
    let Some(zoom) = ui_entity(world, PREVIEW_CHANNEL_ZOOM) else {
        return;
    };
    let pointer = world
        .get_resource::<UiFrameInput>()
        .map(|input| input.0.pointer)
        .or_else(|| {
            world
                .get_resource::<UiInputState>()
                .map(|input| input.pointer)
        })
        .unwrap_or_default();
    let top_hit = ignit_ui::hit_test(world, pointer).map(|hit| hit.entity);
    let mut hovered_texture = None;
    let mut hovered_rect = None;
    'search: for prefix in [PREVIEW_CHANNEL_PREFIX, ADD_CHANNEL_PREFIX] {
        for key in [
            "base_color",
            "metallic",
            "roughness",
            "normal",
            "occlusion",
            "emissive",
        ] {
            let id = format!("{prefix}{key}_preview");
            let Some(entity) = ui_entity(world, &id) else {
                continue;
            };
            let Some(computed) = world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
            else {
                continue;
            };
            if !computed.visible
                || !computed.rect.contains(pointer)
                || !computed.clip.is_none_or(|clip| clip.contains(pointer))
            {
                continue;
            }
            if !top_hit.is_some_and(|top| ui_ancestor_or_self(world, top, entity)) {
                continue;
            }
            let texture = world
                .get_component_store::<UiImage>()
                .and_then(|store| store.get_component(entity.index).cloned())
                .map(|image| image.texture)
                .unwrap_or_default();
            if texture.is_empty() {
                continue;
            }
            hovered_texture = Some(texture);
            hovered_rect = Some(computed.rect);
            break 'search;
        }
    }
    let Some(texture) = hovered_texture else {
        set_node_visible(world, PREVIEW_CHANNEL_ZOOM, false);
        return;
    };
    let current = world
        .get_component_store::<UiImage>()
        .and_then(|store| store.get_component(zoom.index).cloned())
        .map(|image| image.texture);
    if current.as_deref() != Some(texture.as_str()) {
        let _ = world.attach_component(&zoom, UiImage::new(texture));
        mark_ui_dirty(world, zoom, UiDirty::PAINT);
    }
    let view = ui_entity(world, ROOT)
        .and_then(|root| {
            world
                .get_component_store::<UiView>()
                .and_then(|store| store.get_component(root.index).copied())
        })
        .unwrap_or_else(|| UiView::new(1440.0, 900.0));
    let view_rect = UiRect::new(
        view.offset.x,
        view.offset.y,
        view.size.width,
        view.size.height,
    );
    let size = PREVIEW_CHANNEL_ZOOM_SIZE;
    let margin = 8.0;
    let gap = 10.0;
    let rect = hovered_rect.unwrap_or(UiRect::new(
        0.0,
        0.0,
        PREVIEW_CHANNEL_THUMB_SIZE,
        PREVIEW_CHANNEL_THUMB_SIZE,
    ));
    let mut x = rect.x - size - gap;
    if x < view_rect.x + margin {
        x = rect.x + rect.width + gap;
    }
    let max_x = (view_rect.x + view_rect.width - size - margin).max(view_rect.x + margin);
    x = x.clamp(view_rect.x + margin, max_x);
    let mut y = rect.y + rect.height * 0.5 - size * 0.5;
    let max_y = (view_rect.y + view_rect.height - size - margin).max(view_rect.y + margin);
    y = y.clamp(view_rect.y + margin, max_y);
    set_overlay_layout(
        world,
        PREVIEW_CHANNEL_ZOOM,
        x - view_rect.x,
        y - view_rect.y,
        size,
        size,
    );
    set_node_visible(world, PREVIEW_CHANNEL_ZOOM, true);
}

fn sync_import_model_panel(world: &mut World, state: &mut EditorAppState) {
    if !state.preview_assets_loaded {
        refresh_preview_assets(state);
    }
    let import_signature = format!(
        "{:?}|{}",
        state.preview_import_assets, state.preview_import_index
    );
    if state.preview_import_assets_signature != import_signature {
        let options = if state.preview_import_assets.is_empty() {
            vec!["(No models found)".to_string()]
        } else {
            state.preview_import_assets.clone()
        };
        set_dropdown_state(
            world,
            ADD_IMPORT_ASSET_DROPDOWN,
            options.clone(),
            state.preview_import_index,
        );
        let images = vec![None; options.len()];
        let popup_width = dropdown_popup_width(&options, &images, 220.0);
        set_dropdown_extras(
            world,
            ADD_IMPORT_ASSET_DROPDOWN,
            Some(popup_width),
            images,
            vec![None; options.len()],
            false,
        );
        let status = if state.preview_import_assets.is_empty() {
            "No glTF models found under Models/".to_string()
        } else {
            format!(
                "Selected: {}",
                state
                    .preview_import_assets
                    .get(state.preview_import_index)
                    .map(String::as_str)
                    .unwrap_or("(none)")
            )
        };
        set_label(world, ADD_IMPORT_STATUS, &status);
        state.preview_import_assets_signature = import_signature;
    }
    let shape_labels: Vec<String> = ADD_SHAPE_OPTIONS
        .iter()
        .map(|(_, label)| (*label).to_string())
        .collect();
    set_dropdown_state(
        world,
        ADD_IMPORT_SHAPE_KIND,
        shape_labels,
        add_shape_kind_index(&state.add_shape),
    );
    let snapshot = draft_material_snapshot();
    update_material_channel_controls(
        world,
        ADD_CHANNEL_PREFIX,
        state,
        None,
        None,
        &snapshot,
        &state.add_material,
    );
}

fn sync_model_preview(world: &mut World, state: &mut EditorAppState) {
    if !state.preview_assets_loaded {
        refresh_preview_assets(state);
    }
    let model = selected_model_snapshot(world);
    let proc_entity = if model.is_none() {
        selected_proc_entity(world)
    } else {
        None
    };
    let target_key = model
        .as_ref()
        .map(|model| format!("model:{}", model.path))
        .or_else(|| {
            proc_entity.as_ref().map(|entity| {
                format!(
                    "entity:{}:{}:{:?}",
                    entity.id, entity.material_name, entity.base_material
                )
            })
        });
    if state.preview_path != target_key {
        state.preview_path = target_key;
        state.preview_selected_material = 0;
        state.preview_materials_signature.clear();
        state.preview_summary_signature.clear();
        state.preview_data = None;
        state.preview_error = None;
        if let Some(model) = &model {
            if model.path.trim().is_empty() {
                state.preview_error = Some("model path is empty".to_string());
            } else {
                match inspect_model(model.path.clone()) {
                    Ok(data) => state.preview_data = Some(data),
                    Err(error) => state.preview_error = Some(error),
                }
            }
        } else if let Some(entity) = &proc_entity {
            state.preview_data = Some(inspect_proc_entity_preview(entity));
        }
        sync_preview_embedded_textures(world, state.preview_data.as_ref());
    }

    let Some(model) = model else {
        set_model_only_preview_controls_visible(world, false);
        if let Some(entity) = proc_entity {
            let summary = format!(
                "ProcGeo: {} ({})\nMaterial: {}\nOverride: {}",
                entity.label,
                entity.id,
                entity.material_name,
                if entity.material_override.is_some() {
                    "custom PBR channels"
                } else {
                    "inherited from scene material"
                }
            );
            update_preview_summary(world, state, &summary);
            sync_preview_material_controls(world, state);
        } else {
            update_preview_summary(
                world,
                state,
                "Select a glTF model or procedural scene entity to inspect its materials.",
            );
            if !state.preview_materials_signature.is_empty() {
                state.preview_materials_signature.clear();
                if let Some(list) = ui_entity(world, MODEL_PREVIEW_MATERIALS) {
                    clear_children(world, list);
                }
            }
            set_node_visible(world, MODEL_PREVIEW_MATERIAL_EDITOR, false);
        }
        return;
    };
    set_model_only_preview_controls_visible(world, true);

    let summary = if let Some(error) = &state.preview_error {
        format!("Asset: {}\nError: {error}", model.path)
    } else if let Some(data) = &state.preview_data {
        let size = data.size();
        let transform = &model.transform;
        let adjustments = &model.import_adjustments;
        let warnings = if data.errors.is_empty() {
            String::new()
        } else {
            format!("\nImport warnings: {}", data.errors.join("; "))
        };
        format!(
            "Asset: {}\nParts: {} · Vertices: {}\nTriangles: {} · Materials: {}\nSize: {:.3} × {:.3} × {:.3}\nBounds: [{:.2}, {:.2}, {:.2}] → [{:.2}, {:.2}, {:.2}]\nImport adj: pos [{:.2}, {:.2}, {:.2}] · scale [{:.2}, {:.2}, {:.2}]\nScene: pos [{:.2}, {:.2}, {:.2}] · scale [{:.2}, {:.2}, {:.2}]\nOverrides: {}{}",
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
            adjustments.position[0],
            adjustments.position[1],
            adjustments.position[2],
            adjustments.scale[0],
            adjustments.scale[1],
            adjustments.scale[2],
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

    // Import adjustment fields: edit only the non-destructive import
    // adjustments, leaving the scene placement transform independent.
    let adjustments = &model.import_adjustments;
    for (axis, value) in ["x", "y", "z"].iter().zip(adjustments.position) {
        set_text_field_if_unfocused(
            world,
            &format!("{PREVIEW_ADJUST_PREFIX}pos_{axis}"),
            &chrome::format_number(value as f64),
        );
    }
    let rotation = quaternion_to_euler_degrees(adjustments.rotation);
    for (axis, value) in ["x", "y", "z"].iter().zip(rotation) {
        set_text_field_if_unfocused(
            world,
            &format!("{PREVIEW_ADJUST_PREFIX}rot_{axis}"),
            &chrome::format_number(value as f64),
        );
    }
    if let Some(data) = &state.preview_data {
        let raw_size = data.size();
        for (index, axis) in ["x", "y", "z"].iter().enumerate() {
            let current_size = raw_size[index] * adjustments.scale[index].abs();
            let field_id = format!("{PREVIEW_TARGET_PREFIX}{axis}");
            if !field_is_focused(world, &field_id) {
                let formatted = chrome::format_number(current_size as f64);
                set_text_field_value(world, &field_id, &formatted);
                state.preview_target_size[index] = formatted;
            }
        }
    }

    sync_preview_material_controls(world, state);
}

fn sync_preview_material_controls(world: &mut World, state: &mut EditorAppState) {
    let data = state.preview_data.clone();
    let overrides = selected_material_overrides(world);
    let material_signature = format!(
        "{}|{}|{:?}",
        data.as_ref().map(|data| data.path.as_str()).unwrap_or(""),
        state.preview_selected_material,
        overrides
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
                    let edited = overrides.iter().any(|entry| {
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
    let Some(selected_material) = selected_material else {
        set_node_visible(world, MODEL_PREVIEW_MATERIAL_EDITOR, false);
        return;
    };
    let Some(snapshot) = selected_material.pbr.as_ref() else {
        set_node_visible(world, MODEL_PREVIEW_MATERIAL_EDITOR, false);
        return;
    };
    let material_name = selected_material
        .name
        .as_deref()
        .unwrap_or("Unnamed material");
    set_label(
        world,
        "editor_app_preview_material_title",
        &format!(
            "{material_name} · part {} slot {}",
            selected_material.part, selected_material.slot
        ),
    );
    let existing_override = overrides
        .iter()
        .find(|entry| {
            entry.part == selected_material.part as u32
                && entry.slot == selected_material.slot as u32
        })
        .map(|entry| entry.material.clone())
        .unwrap_or_default();
    let Some(data) = data.as_ref() else {
        set_node_visible(world, MODEL_PREVIEW_MATERIAL_EDITOR, false);
        return;
    };
    set_node_visible(world, MODEL_PREVIEW_MATERIAL_EDITOR, true);
    update_material_channel_controls(
        world,
        PREVIEW_CHANNEL_PREFIX,
        state,
        Some(data),
        Some(&selected_material),
        snapshot,
        &existing_override,
    );
}

fn effective_base_color(
    existing: &PbrMaterialOverride,
    snapshot: &PbrMaterialSnapshot,
) -> PbrColorChannelOverride {
    existing
        .base_color
        .clone()
        .unwrap_or_else(|| PbrColorChannelOverride {
            mode: if snapshot.base_color_texture.is_some() {
                PbrChannelMode::Texture
            } else {
                PbrChannelMode::Value
            },
            value: snapshot.base_color,
            texture: None,
        })
}

fn effective_scalar(
    existing: Option<&PbrScalarChannelOverride>,
    baseline_texture: bool,
    baseline_value: f32,
) -> PbrScalarChannelOverride {
    existing.cloned().unwrap_or(PbrScalarChannelOverride {
        mode: if baseline_texture {
            PbrChannelMode::Texture
        } else {
            PbrChannelMode::Value
        },
        value: baseline_value,
        texture: None,
    })
}

fn effective_normal(
    existing: Option<&PbrTextureChannelOverride>,
    snapshot: &PbrMaterialSnapshot,
) -> PbrTextureChannelOverride {
    existing.cloned().unwrap_or(PbrTextureChannelOverride {
        mode: if snapshot.normal_texture.is_some() {
            PbrChannelMode::Texture
        } else {
            PbrChannelMode::Value
        },
        texture: None,
    })
}

fn effective_emissive(
    existing: &PbrMaterialOverride,
    snapshot: &PbrMaterialSnapshot,
) -> PbrColorChannelOverride {
    existing
        .emissive
        .clone()
        .unwrap_or_else(|| PbrColorChannelOverride {
            mode: if snapshot.emissive_texture.is_some() {
                PbrChannelMode::Texture
            } else {
                PbrChannelMode::Value
            },
            value: snapshot.emissive,
            texture: None,
        })
}

fn effective_alpha(
    existing: &PbrMaterialOverride,
    snapshot: &PbrMaterialSnapshot,
) -> ignit_shader_pbr::PbrAlphaOverride {
    existing
        .alpha
        .clone()
        .unwrap_or(ignit_shader_pbr::PbrAlphaOverride {
            mode: snapshot.alpha_mode,
            factor: snapshot.alpha_factor,
            cutoff: snapshot.alpha_cutoff,
        })
}

fn update_material_channel_controls(
    world: &mut World,
    prefix: &str,
    state: &EditorAppState,
    data: Option<&ModelPreviewData>,
    selected_material: Option<&MaterialPreview>,
    snapshot: &PbrMaterialSnapshot,
    existing: &PbrMaterialOverride,
) {
    let model_textures = model_texture_files(snapshot);
    let channel_key = |channel: &str| match (data, selected_material) {
        (Some(data), Some(selected_material)) => Some(preview_embedded_key(
            data,
            selected_material.part,
            selected_material.slot,
            channel,
        )),
        _ => None,
    };
    let first_label = data.is_none().then_some("(None)");
    let color_channels = [
        (
            "base_color",
            effective_base_color(existing, snapshot),
            snapshot.base_color_texture.as_ref(),
        ),
        (
            "emissive",
            effective_emissive(existing, snapshot),
            snapshot.emissive_texture.as_ref(),
        ),
    ];
    for (key, channel, inherited) in color_channels {
        let embedded_key = channel_key(key);
        let mode_index = if channel.mode == PbrChannelMode::Texture {
            1
        } else {
            0
        };
        set_dropdown_state(
            world,
            &format!("{prefix}{key}_mode"),
            vec!["Value".to_string(), "Texture".to_string()],
            mode_index,
        );
        set_text_field_if_unfocused(
            world,
            &format!("{prefix}{key}_value"),
            &format_hex_linear(channel.value),
        );
        let value_visible = channel.mode == PbrChannelMode::Value;
        set_node_visible(world, &format!("{prefix}{key}_value"), value_visible);
        let picker = texture_options(
            state,
            channel.texture.as_deref(),
            inherited,
            &model_textures,
            embedded_key.as_deref(),
            first_label,
        );
        let popup_width = dropdown_popup_width(&picker.labels, &picker.images, 178.0);
        let texture_id = format!("{prefix}{key}_texture");
        set_dropdown_state(world, &texture_id, picker.labels, picker.selected);
        set_dropdown_extras(
            world,
            &texture_id,
            Some(popup_width),
            picker.images,
            picker.header_labels,
            false,
        );
        set_node_visible(world, &texture_id, !value_visible);
        set_node_visible(world, &format!("{prefix}{key}_browse"), !value_visible);
        update_channel_texture_preview(
            world,
            prefix,
            key,
            channel.mode,
            channel.texture.as_deref(),
            inherited,
            embedded_key.as_deref(),
        );
    }

    let scalar_channels = [
        (
            "metallic",
            effective_scalar(
                existing.metallic.as_ref(),
                snapshot.metallic_texture.is_some(),
                snapshot.metallic,
            ),
            snapshot.metallic_texture.as_ref(),
        ),
        (
            "roughness",
            effective_scalar(
                existing.roughness.as_ref(),
                snapshot.roughness_texture.is_some(),
                snapshot.roughness,
            ),
            snapshot.roughness_texture.as_ref(),
        ),
        (
            "occlusion",
            effective_scalar(
                existing.occlusion.as_ref(),
                snapshot.occlusion_texture.is_some(),
                snapshot.occlusion,
            ),
            snapshot.occlusion_texture.as_ref(),
        ),
    ];
    for (key, channel, inherited) in scalar_channels {
        let embedded_key = channel_key(key);
        let mode_index = if channel.mode == PbrChannelMode::Texture {
            1
        } else {
            0
        };
        set_dropdown_state(
            world,
            &format!("{prefix}{key}_mode"),
            vec!["Value".to_string(), "Texture".to_string()],
            mode_index,
        );
        set_text_field_if_unfocused(
            world,
            &format!("{prefix}{key}_value"),
            &chrome::format_number(channel.value as f64),
        );
        let value_visible = channel.mode == PbrChannelMode::Value;
        set_node_visible(world, &format!("{prefix}{key}_value"), value_visible);
        let picker = texture_options(
            state,
            channel.texture.as_deref(),
            inherited,
            &model_textures,
            embedded_key.as_deref(),
            first_label,
        );
        let popup_width = dropdown_popup_width(&picker.labels, &picker.images, 178.0);
        let texture_id = format!("{prefix}{key}_texture");
        set_dropdown_state(world, &texture_id, picker.labels, picker.selected);
        set_dropdown_extras(
            world,
            &texture_id,
            Some(popup_width),
            picker.images,
            picker.header_labels,
            false,
        );
        set_node_visible(world, &texture_id, !value_visible);
        set_node_visible(world, &format!("{prefix}{key}_browse"), !value_visible);
        update_channel_texture_preview(
            world,
            prefix,
            key,
            channel.mode,
            channel.texture.as_deref(),
            inherited,
            embedded_key.as_deref(),
        );
    }

    let embedded_key = channel_key("normal");
    let normal = effective_normal(existing.normal.as_ref(), snapshot);
    let normal_texture = normal.mode == PbrChannelMode::Texture;
    set_dropdown_state(
        world,
        &format!("{prefix}normal_mode"),
        vec!["Value".to_string(), "Texture".to_string()],
        if normal_texture { 1 } else { 0 },
    );
    let picker = texture_options(
        state,
        normal.texture.as_deref(),
        snapshot.normal_texture.as_ref(),
        &model_textures,
        embedded_key.as_deref(),
        first_label,
    );
    let popup_width = dropdown_popup_width(&picker.labels, &picker.images, 178.0);
    let normal_texture_id = format!("{prefix}normal_texture");
    set_dropdown_state(world, &normal_texture_id, picker.labels, picker.selected);
    set_dropdown_extras(
        world,
        &normal_texture_id,
        Some(popup_width),
        picker.images,
        picker.header_labels,
        false,
    );
    set_node_visible(world, &format!("{prefix}normal_flat"), !normal_texture);
    set_node_visible(world, &normal_texture_id, normal_texture);
    set_node_visible(world, &format!("{prefix}normal_browse"), normal_texture);
    update_channel_texture_preview(
        world,
        prefix,
        "normal",
        normal.mode,
        normal.texture.as_deref(),
        snapshot.normal_texture.as_ref(),
        embedded_key.as_deref(),
    );

    let alpha = effective_alpha(existing, snapshot);
    let alpha_mode_index = match alpha.mode {
        PbrAlphaMode::Opaque => 0,
        PbrAlphaMode::Mask => 1,
        PbrAlphaMode::Blend => 2,
    };
    set_dropdown_state(
        world,
        &format!("{prefix}alpha_mode"),
        vec![
            "Opaque".to_string(),
            "Mask".to_string(),
            "Blend".to_string(),
        ],
        alpha_mode_index,
    );
    set_text_field_if_unfocused(
        world,
        &format!("{prefix}alpha_factor"),
        &chrome::format_number(alpha.factor as f64),
    );
    set_text_field_if_unfocused(
        world,
        &format!("{prefix}alpha_cutoff"),
        &chrome::format_number(alpha.cutoff as f64),
    );
    set_node_visible(
        world,
        &format!("{prefix}alpha_cutoff_row"),
        alpha.mode == PbrAlphaMode::Mask,
    );
}

fn edit_selected_material_override(
    world: &mut World,
    state: &mut EditorAppState,
    edit: impl FnOnce(&mut PbrMaterialOverride, &PbrMaterialSnapshot),
) -> bool {
    let Some(entry) = state
        .preview_data
        .as_ref()
        .and_then(|data| data.materials.get(state.preview_selected_material))
        .cloned()
    else {
        state.status = "Select a material first".to_string();
        return false;
    };
    let Some(snapshot) = entry.pbr.clone() else {
        state.status = "Material does not use a standard PBR layout".to_string();
        return false;
    };
    let overrides = selected_material_overrides(world);
    let mut updated = overrides
        .iter()
        .find(|override_entry| {
            override_entry.part == entry.part as u32 && override_entry.slot == entry.slot as u32
        })
        .map(|override_entry| override_entry.material.clone())
        .unwrap_or_default();
    edit(&mut updated, &snapshot);
    let material = (!updated.is_empty()).then_some(updated);
    let is_entity =
        selected_model_snapshot(world).is_none() && selected_proc_entity(world).is_some();
    let part = entry.part as u32;
    let slot = entry.slot as u32;
    let result = edit_scene_document_live(world, |document| {
        if is_entity {
            document.set_selected_entity_material_override(material)
        } else {
            document.set_selected_model_material_override(part, slot, material)
        }
    });
    match result {
        Ok(()) => {
            state.status = "Updated material".to_string();
            true
        }
        Err(error) => {
            state.status = error;
            false
        }
    }
}

fn parse_channel_field(field: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = field.strip_prefix("base_color_") {
        Some(("base_color", rest))
    } else if let Some(rest) = field.strip_prefix("emissive_") {
        Some(("emissive", rest))
    } else if let Some(rest) = field.strip_prefix("metallic_") {
        Some(("metallic", rest))
    } else if let Some(rest) = field.strip_prefix("roughness_") {
        Some(("roughness", rest))
    } else if let Some(rest) = field.strip_prefix("normal_") {
        Some(("normal", rest))
    } else if let Some(rest) = field.strip_prefix("occlusion_") {
        Some(("occlusion", rest))
    } else if let Some(rest) = field.strip_prefix("alpha_") {
        Some(("alpha", rest))
    } else {
        None
    }
}

/// Validates raw channel input, returning an empty error for values that are
/// simply incomplete while typing and a user-facing message for bad colours.
fn validate_material_channel_raw(channel: &str, action: &str, raw: &str) -> Result<(), String> {
    if matches!(action, "value")
        && (channel == "base_color" || channel == "emissive")
        && parse_hex_linear(raw).is_none()
    {
        return Err(format!("invalid colour '{raw}'"));
    }
    if matches!(action, "factor" | "cutoff") && raw.trim().parse::<f32>().is_err() {
        return Err(String::new());
    }
    if matches!(action, "value")
        && matches!(channel, "metallic" | "roughness" | "occlusion")
        && raw.trim().parse::<f32>().is_err()
    {
        return Err(String::new());
    }
    if matches!(action, "texture") && raw.trim().parse::<usize>().is_err() {
        return Err(String::new());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_channel_override_edit(
    updated: &mut PbrMaterialOverride,
    snapshot: &PbrMaterialSnapshot,
    channel: &str,
    action: &str,
    raw: &str,
    texture: Option<String>,
) {
    match (channel, action) {
        ("base_color", "mode") => {
            let mut value = effective_base_color(updated, snapshot);
            value.mode = if raw == "0" {
                PbrChannelMode::Value
            } else {
                PbrChannelMode::Texture
            };
            updated.base_color = Some(value);
        }
        ("base_color", "value") => {
            let mut value = effective_base_color(updated, snapshot);
            if let Some(color) = parse_hex_linear(raw) {
                let previous_alpha = value.value[3];
                value.value = color;
                value.value[3] = if updated.alpha.is_none() {
                    previous_alpha
                } else {
                    color[3]
                };
            }
            updated.base_color = Some(value);
        }
        ("base_color", "texture") => {
            let mut value = effective_base_color(updated, snapshot);
            value.mode = PbrChannelMode::Texture;
            value.texture = texture;
            updated.base_color = Some(value);
        }
        ("metallic", "mode") | ("roughness", "mode") | ("occlusion", "mode") => {
            let (baseline_texture, baseline_value) = match channel {
                "metallic" => (snapshot.metallic_texture.is_some(), snapshot.metallic),
                "roughness" => (snapshot.roughness_texture.is_some(), snapshot.roughness),
                _ => (snapshot.occlusion_texture.is_some(), snapshot.occlusion),
            };
            let existing = match channel {
                "metallic" => updated.metallic.as_ref(),
                "roughness" => updated.roughness.as_ref(),
                _ => updated.occlusion.as_ref(),
            };
            let mut value = effective_scalar(existing, baseline_texture, baseline_value);
            value.mode = if raw == "0" {
                PbrChannelMode::Value
            } else {
                PbrChannelMode::Texture
            };
            match channel {
                "metallic" => updated.metallic = Some(value),
                "roughness" => updated.roughness = Some(value),
                _ => updated.occlusion = Some(value),
            }
        }
        ("metallic", "value") | ("roughness", "value") | ("occlusion", "value") => {
            let (baseline_texture, baseline_value) = match channel {
                "metallic" => (snapshot.metallic_texture.is_some(), snapshot.metallic),
                "roughness" => (snapshot.roughness_texture.is_some(), snapshot.roughness),
                _ => (snapshot.occlusion_texture.is_some(), snapshot.occlusion),
            };
            let existing = match channel {
                "metallic" => updated.metallic.as_ref(),
                "roughness" => updated.roughness.as_ref(),
                _ => updated.occlusion.as_ref(),
            };
            let mut value = effective_scalar(existing, baseline_texture, baseline_value);
            if let Ok(parsed) = raw.trim().parse::<f32>() {
                value.value = parsed.clamp(0.0, 1.0);
            }
            match channel {
                "metallic" => updated.metallic = Some(value),
                "roughness" => updated.roughness = Some(value),
                _ => updated.occlusion = Some(value),
            }
        }
        ("metallic", "texture") | ("roughness", "texture") | ("occlusion", "texture") => {
            let (baseline_texture, baseline_value) = match channel {
                "metallic" => (snapshot.metallic_texture.is_some(), snapshot.metallic),
                "roughness" => (snapshot.roughness_texture.is_some(), snapshot.roughness),
                _ => (snapshot.occlusion_texture.is_some(), snapshot.occlusion),
            };
            let existing = match channel {
                "metallic" => updated.metallic.as_ref(),
                "roughness" => updated.roughness.as_ref(),
                _ => updated.occlusion.as_ref(),
            };
            let mut value = effective_scalar(existing, baseline_texture, baseline_value);
            value.mode = PbrChannelMode::Texture;
            value.texture = texture;
            match channel {
                "metallic" => updated.metallic = Some(value),
                "roughness" => updated.roughness = Some(value),
                _ => updated.occlusion = Some(value),
            }
        }
        ("normal", "mode") => {
            let mut value = effective_normal(updated.normal.as_ref(), snapshot);
            value.mode = if raw == "0" {
                PbrChannelMode::Value
            } else {
                PbrChannelMode::Texture
            };
            updated.normal = Some(value);
        }
        ("normal", "texture") => {
            let mut value = effective_normal(updated.normal.as_ref(), snapshot);
            value.mode = PbrChannelMode::Texture;
            value.texture = texture;
            updated.normal = Some(value);
        }
        ("emissive", "mode") => {
            let mut value = effective_emissive(updated, snapshot);
            value.mode = if raw == "0" {
                PbrChannelMode::Value
            } else {
                PbrChannelMode::Texture
            };
            updated.emissive = Some(value);
        }
        ("emissive", "value") => {
            let mut value = effective_emissive(updated, snapshot);
            if let Some(color) = parse_hex_linear(raw) {
                value.value = color;
            }
            updated.emissive = Some(value);
        }
        ("emissive", "texture") => {
            let mut value = effective_emissive(updated, snapshot);
            value.mode = PbrChannelMode::Texture;
            value.texture = texture;
            updated.emissive = Some(value);
        }
        ("alpha", "mode") => {
            let mut value = effective_alpha(updated, snapshot);
            value.mode = match raw {
                "1" => PbrAlphaMode::Mask,
                "2" => PbrAlphaMode::Blend,
                _ => PbrAlphaMode::Opaque,
            };
            updated.alpha = Some(value);
        }
        ("alpha", "factor") => {
            let mut value = effective_alpha(updated, snapshot);
            if let Ok(parsed) = raw.trim().parse::<f32>() {
                value.factor = parsed.clamp(0.0, 1.0);
            }
            updated.alpha = Some(value);
        }
        ("alpha", "cutoff") => {
            let mut value = effective_alpha(updated, snapshot);
            if let Ok(parsed) = raw.trim().parse::<f32>() {
                value.cutoff = parsed.clamp(0.0, 1.0);
            }
            updated.alpha = Some(value);
        }
        _ => {}
    }
}

fn apply_preview_channel_event(
    world: &mut World,
    state: &mut EditorAppState,
    field: &str,
    raw: &str,
) {
    let Some((channel, action)) = parse_channel_field(field) else {
        return;
    };
    if let Err(message) = validate_material_channel_raw(channel, action, raw) {
        if !message.is_empty() {
            state.status = message;
        }
        return;
    }
    let snapshot = state
        .preview_data
        .as_ref()
        .and_then(|data| data.materials.get(state.preview_selected_material))
        .and_then(|material| material.pbr.clone());
    let texture = snapshot
        .as_ref()
        .and_then(|snapshot| texture_from_index(state, snapshot, raw));
    let _ = edit_selected_material_override(world, state, |updated, snapshot| {
        apply_channel_override_edit(updated, snapshot, channel, action, raw, texture);
    });
}

fn apply_add_material_channel_event(state: &mut EditorAppState, field: &str, raw: &str) {
    let Some((channel, action)) = parse_channel_field(field) else {
        return;
    };
    if let Err(message) = validate_material_channel_raw(channel, action, raw) {
        if !message.is_empty() {
            state.status = message;
        }
        return;
    }
    let snapshot = draft_material_snapshot();
    let texture = texture_from_index(state, &snapshot, raw);
    let mut updated = std::mem::take(&mut state.add_material);
    apply_channel_override_edit(&mut updated, &snapshot, channel, action, raw, texture);
    state.add_material = updated;
    state.status = "Updated new material".to_string();
}

fn apply_preview_adjust_event(
    world: &mut World,
    state: &mut EditorAppState,
    field: &str,
    raw: &str,
) {
    let Ok(value) = raw.trim().parse::<f32>() else {
        return;
    };
    let Some(model) = selected_model_snapshot(world) else {
        return;
    };
    let mut adjustments = model.import_adjustments.clone();
    match field {
        "pos_x" => adjustments.position[0] = value,
        "pos_y" => adjustments.position[1] = value,
        "pos_z" => adjustments.position[2] = value,
        "rot_x" | "rot_y" | "rot_z" => {
            let mut rotation = quaternion_to_euler_degrees(adjustments.rotation);
            let index = match field {
                "rot_x" => 0,
                "rot_y" => 1,
                _ => 2,
            };
            rotation[index] = value;
            adjustments.rotation = euler_degrees_to_quaternion(rotation);
        }
        _ => return,
    }
    match edit_scene_document_live(world, |document| {
        document.set_selected_model_import_adjustments(adjustments)
    }) {
        Ok(()) => state.status = "Updated import adjustments".to_string(),
        Err(error) => state.status = error,
    }
}

fn set_scene_tool_for_mode(world: &World, state: &mut EditorAppState, tool: SceneTransformTool) {
    if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
        set_active_scene_tool(state, tool);
    } else {
        set_scene_tool(state, tool);
    }
}

fn set_scene_orientation_for_mode(
    world: &World,
    state: &mut EditorAppState,
    orientation: TransformOrientation,
) {
    if active_document_mode(world) == Some(EditorDocumentMode::Scene2d) {
        set_active_scene_orientation(state, orientation);
    } else {
        set_scene_orientation(state, orientation);
    }
}

fn set_scene_tool(state: &mut EditorAppState, tool: SceneTransformTool) {
    state.scene_view.tool = tool;
    state.status = format!("{} tool", tool.label());
}

fn set_scene_orientation(state: &mut EditorAppState, orientation: TransformOrientation) {
    state.scene_view.orientation = orientation;
    state.status = format!("{} orientation", orientation.label());
}

fn toggle_preview_isolation(world: &mut World, state: &mut EditorAppState) {
    let isolated = state.scene_view.toggle_isolated_selection(world);
    if let Some(id) = isolated {
        let _ = state.scene_view.focus_selection(world);
        state.status = format!("Isolating {id} (P to show all)");
    } else if state.scene_view.isolated().is_none() {
        state.status = "Isolation cleared (all objects visible)".to_string();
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
    state.status = "Reloaded model preview".to_string();
}

fn reset_selected_import_adjustments(world: &mut World, state: &mut EditorAppState) {
    match edit_scene_document(world, "Reset import adjustments", |document| {
        document.set_selected_model_import_adjustments(TransformDef::default())
    }) {
        Ok(()) => state.status = "Reset import adjustments".to_string(),
        Err(error) => state.status = error,
    }
}

fn fit_selected_model(world: &mut World, state: &mut EditorAppState) {
    let Some(data) = state.preview_data.clone() else {
        state.status = "Select a model with a loaded preview first".to_string();
        return;
    };
    let Some(model) = selected_model_snapshot(world) else {
        state.status = "Select a model first".to_string();
        return;
    };
    let raw_size = data.size();
    let mut adjustments = model.import_adjustments;
    let mut target = [0.0_f32; 3];
    for index in 0..3 {
        target[index] = state.preview_target_size[index]
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| *value > 0.0)
            .unwrap_or(raw_size[index] * adjustments.scale[index].abs());
        if raw_size[index].abs() > 1.0e-6 {
            adjustments.scale[index] = target[index] / raw_size[index];
        }
    }
    match edit_scene_document(world, "Fit model import size", |document| {
        document.set_selected_model_import_adjustments(adjustments)
    }) {
        Ok(()) => {
            state.status = format!(
                "Fitted import size to [{:.2}, {:.2}, {:.2}]",
                target[0], target[1], target[2]
            )
        }
        Err(error) => state.status = error,
    }
}

fn place_selected_model_at_view_target(world: &mut World, state: &mut EditorAppState) {
    let Some(model) = selected_model_snapshot(world) else {
        state.status = "Select a model first".to_string();
        return;
    };
    let target = state.scene_view.placement_target();
    let mut transform = model.transform;
    transform.position = [target.x, target.y, target.z];
    match edit_scene_document(world, "Place model at view target", |document| {
        document.set_selected_model_transform(transform)
    }) {
        Ok(()) => {
            state.status = format!(
                "Placed model at [{:.2}, {:.2}, {:.2}]",
                target.x, target.y, target.z
            )
        }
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

fn apply_material_override_to_selected_model(
    document: &mut SceneEditorDocument,
    data: &ModelPreviewData,
    material: &PbrMaterialOverride,
) -> Result<(), String> {
    for entry in &data.materials {
        document.set_selected_model_material_override(
            entry.part as u32,
            entry.slot as u32,
            Some(material.clone()),
        )?;
    }
    Ok(())
}

fn import_model_from_path(
    world: &mut World,
    state: &mut EditorAppState,
    path: &str,
    material_override: Option<PbrMaterialOverride>,
    target_override: Option<cgmath::Point3<f32>>,
) -> Result<(), String> {
    let data = inspect_model(path.to_string())?;
    let target = target_override.unwrap_or_else(|| state.scene_view.placement_target());
    let adjustments = data.suggested_transform(2.0);
    let transform = TransformDef {
        position: [target.x, target.y, target.z],
        rotation: [1.0, 0.0, 0.0, 0.0],
        scale: [1.0, 1.0, 1.0],
    };
    let draft_override = material_override.filter(|material| !material.is_empty());
    edit_scene_document(world, "Import model", |document| {
        document.add_model_imported(path, transform, adjustments)?;
        if let Some(material) = draft_override {
            apply_material_override_to_selected_model(document, &data, &material)?;
        }
        Ok(())
    })?;
    sync_preview_embedded_textures(world, Some(&data));
    state.preview_path = Some(format!("model:{path}"));
    state.preview_error = None;
    state.preview_data = Some(data);
    state.preview_selected_material = 0;
    state.preview_summary_signature.clear();
    state.preview_materials_signature.clear();
    state.inspector_signature.clear();
    state.status = format!("Imported {path}");
    Ok(())
}

fn import_model_from_preview(world: &mut World, state: &mut EditorAppState) {
    let Some(path) = state
        .preview_import_assets
        .get(state.preview_import_index)
        .cloned()
    else {
        state.status = "No model selected to import".to_string();
        return;
    };
    let draft_override = (!state.add_material.is_empty()).then(|| state.add_material.clone());
    if let Err(error) = import_model_from_path(world, state, &path, draft_override, None) {
        state.status = error.clone();
        notify(
            world,
            UiNotificationSeverity::Warning,
            "Model import failed",
            error,
            "editor-model-import",
        );
    }
}

fn show_floating_dialog(world: &mut World, state: &mut EditorAppState, id: &str, status: &str) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    if let Some(store) = world.get_component_store_mut::<ignit_ui::UiWidget>() {
        let store = store.get_mut_store();
        if let Some(widget) = store.get_component_mut(entity.index)
            && let ignit_ui::UiWidgetSpec::FloatingWindow { open, .. } = &mut widget.spec
        {
            *open = true;
        }
    }
    set_node_visible(world, id, true);
    ignit_ui::raise_window(world, &UiId::from(id));
    state.status = status.to_string();
}

fn show_add_shape_window(world: &mut World, state: &mut EditorAppState) {
    show_floating_dialog(world, state, ADD_SHAPE_WINDOW, "Add Shape");
    position_shape_dialog_above_settings(world, ADD_SHAPE_WINDOW, 360.0, 190.0);
}

fn show_add_shape_2d_window(world: &mut World, state: &mut EditorAppState) {
    show_floating_dialog(world, state, ADD_SHAPE_2D_WINDOW, "Add 2D Shape");
    position_shape_dialog_above_settings(world, ADD_SHAPE_2D_WINDOW, 380.0, 430.0);
}

fn position_shape_dialog_above_settings(world: &mut World, id: &str, width: f32, height: f32) {
    let Some(viewport) = viewport_rect(world) else {
        return;
    };
    let settings = ui_entity(world, OBJECT_SETTINGS).and_then(|entity| {
        world
            .get_component_store::<ignit_ui::UiComputed>()
            .and_then(|store| store.get_component(entity.index).copied())
            .filter(|computed| {
                computed.visible && computed.rect.width > 0.0 && computed.rect.height > 0.0
            })
            .map(|computed| computed.rect)
    });
    let width = width.min((viewport.width - 16.0).max(160.0));
    let height = height.min((viewport.height - 16.0).max(120.0));
    let settings_x = settings.map(|rect| rect.x).unwrap_or(viewport.x + 10.0);
    let min_y = viewport.y + VIEWPORT_TAB_HEIGHT + 54.0;
    let max_y = (viewport.y + viewport.height - height - 4.0).max(min_y);
    let bottom = settings
        .map(|rect| rect.y - 8.0)
        .unwrap_or(viewport.y + viewport.height - 10.0);
    let above_y = bottom - height;
    let (mut x, y) = if above_y >= min_y {
        (settings_x, above_y.min(max_y))
    } else if let Some(settings_rect) = settings {
        let right_x = settings_rect.x + settings_rect.width + 12.0;
        if right_x + width <= viewport.x + viewport.width - 4.0 {
            let aligned_y =
                (settings_rect.y + settings_rect.height - height).clamp(min_y, max_y.max(min_y));
            (right_x, aligned_y)
        } else {
            (settings_x, above_y.max(min_y).min(max_y))
        }
    } else {
        (settings_x, above_y.max(min_y).min(max_y))
    };
    x = x.clamp(
        viewport.x + 4.0,
        (viewport.x + viewport.width - width - 4.0).max(viewport.x + 4.0),
    );
    set_overlay_layout(world, id, x, y, width, height);
}

fn add_shape_2d_from_dialog(world: &mut World, state: &mut EditorAppState) {
    let valid_color = parse_hex_linear(&state.add_shape_2d.color);
    let width = state.add_shape_2d.width.trim().parse::<f32>();
    let height = state.add_shape_2d.height.trim().parse::<f32>();
    let edges = state.add_shape_2d.edges.trim().parse::<u32>();
    let (width, height, edges, color) = match (width, height, edges, valid_color) {
        (Ok(width), Ok(height), Ok(edges), Some(color))
            if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 =>
        {
            (width, height, edges, color)
        }
        _ => {
            state.status = "Enter positive 2D shape dimensions, valid polygon edges, and a #RRGGBB/#RRGGBBAA color".to_string();
            return;
        }
    };
    let (_, kind_label) = ADD_SHAPE_2D_OPTIONS
        .get(state.add_shape_2d.kind)
        .copied()
        .unwrap_or(("Rect", "Rect"));
    if kind_label == "Polygon" && edges < 3 {
        state.status = "Polygon shapes require at least 3 edges".to_string();
        return;
    }
    let shape_kind = match kind_label {
        "Triangle" => ignit_2d::Scene2DShapeKind::Triangle,
        "Circle" => ignit_2d::Scene2DShapeKind::Circle,
        "Polygon" => ignit_2d::Scene2DShapeKind::Polygon {
            edges: edges.max(3),
        },
        _ => ignit_2d::Scene2DShapeKind::Rect,
    };
    let label = state.add_shape_2d.label.trim().to_string();
    let label = if label.is_empty() {
        kind_label.to_string()
    } else {
        label
    };
    let position = [state.scene2d_view.eye[0], state.scene2d_view.eye[1]];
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
                        .downcast_mut::<Scene2DEditorDocument>()
                        .ok_or_else(|| "active document is not a 2D scene".to_string())?;
                    let parent = scene.insertion_parent();
                    scene.add_shape_in_parent(
                        ignit_2d::Scene2DShape {
                            id: None,
                            label: Some(label.clone()),
                            shape: shape_kind,
                            size: [width, height],
                            transform: ignit_2d::Scene2DTransform::from_translation(position),
                            color,
                            ..ignit_2d::Scene2DShape::default()
                        },
                        parent.as_deref(),
                    )?;
                    Ok(())
                });
            if result.is_err() {
                shell.cancel_edit();
            } else {
                shell.commit_pending("Add 2D shape");
            }
            result
        })
        .unwrap_or_else(|| Err("editor shell missing".to_string()));
    match result {
        Ok(()) => {
            state.inspector_signature.clear();
            state.status = format!("Added 2D {label} — adjust in Object Settings");
        }
        Err(error) => state.status = error,
    }
}

fn show_import_model_window(world: &mut World, state: &mut EditorAppState) {
    show_floating_dialog(world, state, IMPORT_MODEL_WINDOW, "Import Model");
}

fn add_shape_from_dialog(world: &mut World, state: &mut EditorAppState) {
    let shape = state.add_shape.clone();
    let label = add_shape_display_label(&shape);
    let target = state.scene_view.placement_target();
    let transform = TransformDef {
        position: [target.x, target.y, target.z],
        rotation: [1.0, 0.0, 0.0, 0.0],
        scale: [1.0, 1.0, 1.0],
    };
    let material = SceneMaterial::Color {
        albedo: [0.7, 0.7, 0.7, 1.0],
        metallic: 0.0,
        roughness: 0.5,
    };
    match edit_scene_document(world, "Add shape", |document| {
        let parent = document.insertion_parent();
        document.add_procedural_entity_in_parent(
            label,
            shape,
            material,
            None,
            transform,
            parent.as_deref(),
        )?;
        Ok(())
    }) {
        Ok(()) => {
            state.preview_path = None;
            state.preview_data = None;
            state.preview_summary_signature.clear();
            state.preview_materials_signature.clear();
            state.inspector_signature.clear();
            state.status = format!("Added {label} — adjust in Object Settings");
        }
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
        state.status = "Select a material first".to_string();
        return;
    };
    let part = entry.part as u32;
    let slot = entry.slot as u32;
    let is_entity =
        selected_model_snapshot(world).is_none() && selected_proc_entity(world).is_some();
    let result = edit_scene_document(world, "Reset material", |document| {
        if is_entity {
            document.set_selected_entity_material_override(None)
        } else {
            document.set_selected_model_material_override(part, slot, None)
        }
    });
    match result {
        Ok(()) => {
            ignit_ui::blur(world);
            state.status = "Reset material to inherited values".to_string();
        }
        Err(error) => state.status = error,
    }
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

fn mark_ui_dirty(world: &mut World, entity: Entity, bits: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>()
        && let Some(dirty) = store.get_mut_store().get_component_mut(entity.index)
    {
        *dirty |= bits;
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

fn rebuild_outliner(world: &mut World, state: &mut EditorAppState) {
    let (active, revision, selection, base_rows, is_scene, single_selection) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        let selection = shell.selection();
        (
            shell.active_id(),
            shell
                .active_document()
                .map(|document| document.state_revision())
                .unwrap_or(0),
            selection.clone(),
            shell.outliner(),
            shell
                .active_document()
                .is_some_and(|document| document.as_any().is::<SceneEditorDocument>()),
            selection.ids().len() == 1,
        )
    };
    let filter = state.outliner_filter.trim().to_lowercase();
    let document_changed = active != state.outliner_document;
    let selection_changed = selection != state.outliner_selection;
    if document_changed {
        state.outliner_anchor = None;
    }
    if is_scene
        && selection_changed
        && single_selection
        && let Some(primary) = selection.primary()
        && !state
            .scene_view
            .object_component_names(world, primary)
            .is_empty()
    {
        state.outliner_expanded.insert(primary.to_string());
    }
    let expanded_signature = outliner_expanded_signature(&state.outliner_expanded);
    if !document_changed
        && active == state.outliner_document
        && revision == state.outliner_revision
        && selection == state.outliner_selection
        && filter == state.outliner_screen_filter_signature
        && expanded_signature == state.outliner_expanded_signature
    {
        return;
    }
    let mut rows = Vec::new();
    for row in base_rows {
        let label_matches = filter.is_empty()
            || row.id.to_lowercase().contains(&filter)
            || row.label.to_lowercase().contains(&filter);
        if !is_scene {
            if !label_matches {
                continue;
            }
            rows.push(EditorOutlinerRow {
                owner_id: row.id,
                label: row.label,
                depth: row.depth,
                ancestors_last: row.ancestors_last,
                is_last: row.is_last,
                has_children: row.has_children,
                expandable: false,
                expanded: false,
                component: false,
            });
            continue;
        }
        let components = state.scene_view.object_component_names(world, &row.id);
        let component_matches: Vec<String> = components
            .iter()
            .filter(|component| filter.is_empty() || component.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        if !label_matches && component_matches.is_empty() {
            continue;
        }
        let has_components = !components.is_empty();
        let expanded = state.outliner_expanded.contains(&row.id);
        let show_children = has_components && expanded && (filter.is_empty() || label_matches);
        let show_matching_children =
            has_components && !filter.is_empty() && !label_matches && !component_matches.is_empty();
        rows.push(EditorOutlinerRow {
            owner_id: row.id.clone(),
            label: row.label.clone(),
            depth: row.depth,
            ancestors_last: row.ancestors_last.clone(),
            is_last: row.is_last,
            has_children: has_components || row.has_children,
            expandable: has_components,
            expanded: expanded || show_matching_children,
            component: false,
        });
        if show_children || show_matching_children {
            let children = if show_matching_children {
                &component_matches
            } else {
                &components
            };
            let mut ancestors_last = row.ancestors_last.clone();
            ancestors_last.push(row.is_last);
            let child_depth = row.depth + 1;
            for (index, component) in children.iter().enumerate() {
                rows.push(EditorOutlinerRow {
                    owner_id: row.id.clone(),
                    label: component.clone(),
                    depth: child_depth,
                    ancestors_last: ancestors_last.clone(),
                    is_last: index + 1 == children.len(),
                    has_children: false,
                    expandable: false,
                    expanded: false,
                    component: true,
                });
            }
        }
    }
    state.outliner_document = active;
    state.outliner_revision = revision;
    state.outliner_selection = selection.clone();
    state.outliner_screen_filter_signature = filter;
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
                format!("{OUTLINER_PREFIX}{index}"),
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
                format!("{OUTLINER_PREFIX}{index}"),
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

fn project_folder_row(
    index: usize,
    folder: &AssetFolder,
    has_children: bool,
    expanded: bool,
    selected: bool,
) -> UiDocumentNode {
    let id = format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{index}");
    let mut style = UiStyle::default().radius(4.0);
    style.background = selected.then(|| UiColor::token("surface_alt"));
    let toggle_id = format!("{PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX}{index}");
    let toggle = if has_children {
        UiDocumentNode::new(toggle_id)
            .layout(
                UiLayout::row()
                    .size(18.0, 20.0)
                    .justify(ignit_ui::UiJustify::Center)
                    .align_items(ignit_ui::UiAlign::Center)
                    .shrink(0.0),
            )
            .focusable()
            .style(UiStyle::default())
            .child(
                UiDocumentNode::new(format!(
                    "{PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX}{index}_label"
                ))
                .text(if expanded { "▾" } else { "▸" })
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
            )
    } else {
        UiDocumentNode::new(format!(
            "{PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX}{index}_spacer"
        ))
        .layout(UiLayout::default().size(18.0, 20.0).shrink(0.0))
    };
    let label = if folder.depth == 0 {
        folder.name.clone()
    } else {
        format!("- {}", folder.name)
    };
    UiDocumentNode::new(id.clone())
        .layout(
            UiLayout::row()
                .width_full()
                .height(24.0)
                .padding_edges(UiEdges {
                    left: ignit_ui::UiLengthPercentage::Length(4.0 + folder.depth as f32 * 14.0),
                    right: ignit_ui::UiLengthPercentage::Length(4.0),
                    top: ignit_ui::UiLengthPercentage::Zero,
                    bottom: ignit_ui::UiLengthPercentage::Zero,
                })
                .gap(2.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .focusable()
        .style(style)
        .child(toggle)
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .text(label)
                .layout(UiLayout::default().grow().shrink(1.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ellipsis: true,
                    ..Default::default()
                })),
        )
}

const PROJECT_THUMBNAIL_EMBED_PREFIX: &str = "embed:explorer:";

fn project_thumbnail_key(path: &str, stamp: &str) -> String {
    format!("{PROJECT_THUMBNAIL_EMBED_PREFIX}{path}:{stamp}")
}

fn asset_entry_stamp(index: &ProjectAssetIndex, path: &str) -> String {
    index
        .catalog()
        .entry(path)
        .and_then(|entry| entry.modified)
        .map(
            |modified| match modified.duration_since(std::time::UNIX_EPOCH) {
                Ok(duration) => duration.as_nanos().to_string(),
                Err(error) => error.duration().as_nanos().to_string(),
            },
        )
        .unwrap_or_else(|| "scan".to_string())
}

fn project_animation_frame_count(duration: f32) -> u32 {
    if !duration.is_finite() || duration <= 0.0 {
        return PROJECT_ANIMATION_MIN_FRAMES;
    }
    ((duration * PROJECT_ANIMATION_TARGET_FPS).ceil() as u32)
        .clamp(PROJECT_ANIMATION_MIN_FRAMES, PROJECT_ANIMATION_MAX_FRAMES)
}

fn project_thumbnail_preview<'a>(
    state: &'a EditorAppState,
    path: &str,
    thumbnail: &'a ProjectThumbnail,
) -> Option<&'a EmbeddedTexturePreview> {
    if state.project_hovered_model.as_deref() == Some(path)
        && let Some(frame) = state.project_hover_frame
        && let Some(animation) = state
            .project_animations
            .get(path)
            .filter(|cache| cache.stamp == thumbnail.stamp)
            .and_then(|cache| cache.animation.as_ref())
        && let Some(preview) = animation.frames.get(frame)
    {
        return Some(preview);
    }
    thumbnail.preview.as_ref()
}

fn populate_project_embedded_textures(
    textures: &mut HashMap<String, UiEmbeddedTexture>,
    state: &EditorAppState,
) {
    textures.retain(|key, _| !key.starts_with(PROJECT_THUMBNAIL_EMBED_PREFIX));
    for (path, thumbnail) in &state.project_thumbnails {
        if let Some(preview) = project_thumbnail_preview(state, path, thumbnail) {
            textures.insert(
                project_thumbnail_key(path, &thumbnail.stamp),
                UiEmbeddedTexture {
                    width: preview.width,
                    height: preview.height,
                    pixels: preview.pixels.clone(),
                },
            );
        }
    }
}

fn sync_project_embedded_textures(world: &mut World, state: &EditorAppState) {
    if let Some(mut textures) = world.get_resource_mut::<UiEmbeddedTextures>() {
        populate_project_embedded_textures(&mut textures.0, state);
    } else {
        let mut textures = HashMap::new();
        populate_project_embedded_textures(&mut textures, state);
        world.insert_resource(UiEmbeddedTextures(textures));
    }
}

fn sync_project_thumbnails(world: &mut World, state: &mut EditorAppState) {
    let models: Vec<(String, String)> = state
        .project_grid
        .iter()
        .filter_map(|item| match item {
            ProjectExplorerItem::File(entry) if entry.kind == AssetKind::Model => Some((
                entry.path.clone(),
                asset_entry_stamp(&state.project_assets, &entry.path),
            )),
            _ => None,
        })
        .collect();
    state
        .project_thumbnails
        .retain(|path, _| state.project_assets.catalog().exists(path));
    state.project_animations.retain(|path, cache| {
        state.project_assets.catalog().exists(path)
            && state
                .project_thumbnails
                .get(path)
                .is_some_and(|thumbnail| thumbnail.stamp == cache.stamp)
    });
    for (path, stamp) in &models {
        if state
            .project_thumbnails
            .get(path)
            .is_some_and(|thumbnail| thumbnail.stamp == *stamp)
        {
            continue;
        }
        let rendered = render_model_thumbnail(path.clone(), 128).ok();
        let (preview, animation_duration) = match rendered {
            Some(thumbnail) => (Some(thumbnail.preview), thumbnail.animation_duration),
            None => (None, None),
        };
        state.project_thumbnails.insert(
            path.clone(),
            ProjectThumbnail {
                stamp: stamp.clone(),
                preview,
                animation_duration,
            },
        );
        state.project_animations.remove(path);
    }
    sync_project_embedded_textures(world, state);
}

fn project_model_texture_key(state: &EditorAppState, path: &str) -> Option<String> {
    let thumbnail = state.project_thumbnails.get(path)?;
    thumbnail
        .preview
        .as_ref()
        .map(|_| project_thumbnail_key(path, &thumbnail.stamp))
}

fn project_item_texture_key(state: &EditorAppState, item: &ProjectExplorerItem) -> Option<String> {
    match item {
        ProjectExplorerItem::Folder { .. } => None,
        ProjectExplorerItem::File(entry) if entry.kind == AssetKind::Texture => {
            Some(format!("asset:{}", entry.path))
        }
        ProjectExplorerItem::File(entry) if entry.kind == AssetKind::Model => {
            project_model_texture_key(state, &entry.path)
        }
        ProjectExplorerItem::File(_) => None,
    }
}

fn update_project_thumbnail_hover(
    world: &mut World,
    state: &mut EditorAppState,
    input: &UiInputState,
) {
    if state.project_drag.as_ref().is_some_and(|drag| drag.active)
        || state.project_context_menu.is_some()
    {
        if state.project_hovered_model.is_some() {
            state.project_hovered_model = None;
            state.project_hover_started = None;
            state.project_hover_frame = None;
            sync_project_embedded_textures(world, state);
        }
        return;
    }
    let hovered_model = ignit_ui::hit_test(world, input.pointer)
        .and_then(|hit| {
            hit.id
                .as_str()
                .strip_prefix(PROJECT_EXPLORER_CARD_PREFIX)
                .and_then(|index| index.parse::<usize>().ok())
        })
        .and_then(|index| state.project_grid.get(index))
        .and_then(|item| match item {
            ProjectExplorerItem::File(entry) if entry.kind == AssetKind::Model => {
                Some(entry.path.clone())
            }
            _ => None,
        });
    let hover_changed = hovered_model != state.project_hovered_model;
    if hover_changed {
        state.project_hovered_model = hovered_model;
        state.project_hover_started = state.project_hovered_model.as_ref().map(|_| Instant::now());
        state.project_hover_frame = None;
    }
    let mut frame_index = None;
    if let Some(path) = state.project_hovered_model.clone()
        && let Some(thumbnail) = state.project_thumbnails.get(&path).cloned()
        && thumbnail.animation_duration.is_some()
    {
        let needs_load = state
            .project_animations
            .get(&path)
            .is_none_or(|cache| cache.stamp != thumbnail.stamp);
        if needs_load {
            let frame_count =
                project_animation_frame_count(thumbnail.animation_duration.unwrap_or(1.0));
            let animation = render_model_thumbnail_animation(path.clone(), 96, frame_count).ok();
            state.project_animations.insert(
                path.clone(),
                ProjectAnimationCache {
                    stamp: thumbnail.stamp.clone(),
                    animation,
                },
            );
        }
        if let Some(animation) = state
            .project_animations
            .get(&path)
            .and_then(|cache| cache.animation.as_ref())
            && !animation.frames.is_empty()
            && animation.duration.is_finite()
            && animation.duration > 0.0
        {
            let elapsed = state
                .project_hover_started
                .map(|started| started.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            let frame = (((elapsed / animation.duration).fract() * animation.frames.len() as f32)
                .floor() as usize)
                % animation.frames.len();
            frame_index = Some(frame);
        }
    }
    let frame_changed = frame_index != state.project_hover_frame;
    if hover_changed || frame_changed {
        state.project_hover_frame = frame_index;
        sync_project_embedded_textures(world, state);
    }
}

fn project_asset_card(
    index: usize,
    item: &ProjectExplorerItem,
    selected: bool,
    show_path: bool,
    thumbnail_key: Option<&str>,
    audio_playing: bool,
    audio_analysis: Option<&AudioAnalysis>,
) -> UiDocumentNode {
    let id = format!("{PROJECT_EXPLORER_CARD_PREFIX}{index}");
    let mut style = UiStyle::default().class("panel").radius(5.0);
    style.background = selected.then(|| UiColor::token("surface_alt"));
    if audio_playing {
        style.border = Some(ignit_ui::UiBorder {
            width: 1.0,
            color: UiColor::token("accent"),
        });
    }
    let (badge, label, texture) = match item {
        ProjectExplorerItem::Folder { name, .. } => ("DIR", format!("{name}/"), None),
        ProjectExplorerItem::File(entry) => {
            let label = if show_path {
                entry.path.clone()
            } else {
                entry.name.clone()
            };
            (entry.kind.badge(), label, thumbnail_key.map(str::to_string))
        }
    };
    let is_audio = matches!(
        item,
        ProjectExplorerItem::File(entry) if entry.kind == AssetKind::Audio
    );
    let preview = if let Some(texture) = texture {
        UiDocumentNode::new(format!("{id}_preview"))
            .layout(UiLayout::default().size(76.0, 76.0).shrink(0.0))
            .style(
                UiStyle::default()
                    .class("panel")
                    .radius(3.0)
                    .image(UiImageStyle::default()),
            )
            .image(UiImage::new(texture))
    } else if is_audio {
        let mut audio_preview = UiDocumentNode::new(format!("{id}_preview"))
            .layout(
                UiLayout::column()
                    .size(76.0, 76.0)
                    .gap(2.0)
                    .justify(ignit_ui::UiJustify::Center)
                    .align_items(ignit_ui::UiAlign::Center)
                    .shrink(0.0),
            )
            .style(UiStyle::default().class("panel").radius(3.0))
            .child(
                UiDocumentNode::new(format!("{id}_audio_icon"))
                    .text(if audio_playing { "■" } else { "▶" })
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 22.0,
                        weight: 600,
                        wrap: ignit_ui::UiTextWrap::NoWrap,
                        color: UiColor::token("accent"),
                        ..Default::default()
                    })),
            );
        if let Some(analysis) = audio_analysis
            && analysis.waveform.buckets() > 0
        {
            audio_preview = audio_preview.child(
                UiDocumentNode::new(format!("{id}_waveform"))
                    .layout(UiLayout::default().size(64.0, 14.0).shrink(0.0))
                    .widget(ignit_ui::UiWidgetSpec::Waveform {
                        minimums: analysis.waveform.minimums.clone(),
                        maximums: analysis.waveform.maximums.clone(),
                        range: analysis.waveform.peak().max(0.001),
                    }),
            );
        }
        audio_preview.child(
            UiDocumentNode::new(format!("{id}_badge"))
                .text(if audio_playing {
                    "AUD · Stop"
                } else {
                    "AUD · Play"
                })
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 10.0,
                    weight: 600,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
        )
    } else {
        UiDocumentNode::new(format!("{id}_preview"))
            .layout(
                UiLayout::row()
                    .size(76.0, 76.0)
                    .justify(ignit_ui::UiJustify::Center)
                    .align_items(ignit_ui::UiAlign::Center)
                    .shrink(0.0),
            )
            .style(UiStyle::default().class("panel").radius(3.0))
            .child(
                UiDocumentNode::new(format!("{id}_badge"))
                    .text(badge)
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 16.0,
                        weight: 600,
                        wrap: ignit_ui::UiTextWrap::NoWrap,
                        color: UiColor::token("text_muted"),
                        ..Default::default()
                    })),
            )
    };
    UiDocumentNode::new(id.clone())
        .layout(
            UiLayout::column()
                .size(108.0, 116.0)
                .padding(4.0)
                .gap(4.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .focusable()
        .style(style)
        .child(preview)
        .child(
            UiDocumentNode::new(format!("{id}_label"))
                .text(label)
                .layout(UiLayout::column().width_full().height(22.0).shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 11.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ellipsis: true,
                    ..Default::default()
                })),
        )
}

fn folder_visible_in_tree(path: &str, collapsed: &HashSet<String>) -> bool {
    if path.is_empty() {
        return true;
    }
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let mut ancestors = vec![String::new()];
    let mut current = String::new();
    for segment in segments.iter().take(segments.len().saturating_sub(1)) {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(segment);
        ancestors.push(current.clone());
    }
    !ancestors
        .iter()
        .any(|ancestor| collapsed.contains(ancestor))
}

fn rebuild_project_explorer(world: &mut World, state: &mut EditorAppState) {
    let index = Arc::clone(&state.project_assets);
    let folders = index.folders();
    let grid = index.items_for_view(&state.project_folder, &state.project_filter);
    let filter_active = !state.project_filter.trim().is_empty();
    if let Some(active) = state.audio_preview.active_path().map(str::to_string)
        && !grid.iter().any(|item| {
            matches!(
                item,
                ProjectExplorerItem::File(entry)
                    if entry.kind == AssetKind::Audio && entry.path == active
            )
        })
    {
        stop_audio_preview(world, state);
        state.status = format!("Stopped audio preview: {active} is no longer visible");
    }
    let mut collapsed: Vec<&str> = state.project_collapsed.iter().map(String::as_str).collect();
    collapsed.sort_unstable();
    let audio_inspection_revision = world
        .get_resource::<AudioInspection>()
        .map_or(0, |inspection| inspection.revision());
    let signature = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        index.signature(),
        state.project_folder,
        state.project_filter,
        state.project_selected.as_deref().unwrap_or(""),
        state.audio_preview.active_path().unwrap_or(""),
        audio_inspection_revision,
        collapsed.join(","),
        filter_active
    );
    if signature != state.project_items_signature {
        state.project_items_signature = signature;
        state.project_folders = folders;
        state.project_grid = grid;
        sync_project_thumbnails(world, state);
        if let Some(tree) = ui_entity(world, PROJECT_EXPLORER_TREE) {
            clear_children(world, tree);
            for (row_index, folder) in state.project_folders.iter().enumerate() {
                if !folder_visible_in_tree(&folder.path, &state.project_collapsed) {
                    continue;
                }
                let child_prefix = if folder.path.is_empty() {
                    String::new()
                } else {
                    format!("{}/", folder.path)
                };
                let has_children = state.project_folders.iter().any(|candidate| {
                    candidate.path != folder.path && candidate.path.starts_with(&child_prefix)
                });
                let expanded = !state.project_collapsed.contains(&folder.path);
                let selected = state.project_folder == folder.path;
                let row = project_folder_row(row_index, folder, has_children, expanded, selected);
                ignit_ui::spawn_subtree(world, &row, tree);
            }
        }
        if let Some(grid_entity) = ui_entity(world, PROJECT_EXPLORER_GRID) {
            clear_children(world, grid_entity);
            if state.project_grid.is_empty() {
                let message = if filter_active {
                    format!("No assets match '{}'.", state.project_filter.trim())
                } else if state.project_folder.is_empty() {
                    "No runtime assets under Assets/. Add files outside Assets/Sources.".to_string()
                } else {
                    format!("No runtime assets in {}.", state.project_folder)
                };
                let empty = UiDocumentNode::new("editor_app_project_empty")
                    .text(message)
                    .layout(UiLayout::column().width_full().shrink(0.0))
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 12.0,
                        wrap: ignit_ui::UiTextWrap::Word,
                        color: UiColor::token("text_muted"),
                        ..Default::default()
                    }));
                ignit_ui::spawn_subtree(world, &empty, grid_entity);
            } else {
                let active_audio_analysis = state.audio_preview.active_path().and_then(|path| {
                    let handle = AudioClipHandle::new(path);
                    world
                        .get_resource::<AudioInspection>()
                        .and_then(|inspection| inspection.analysis(&handle))
                });
                for (card_index, item) in state.project_grid.iter().enumerate() {
                    let selected = state.project_selected.as_deref() == Some(item.path());
                    let texture = project_item_texture_key(state, item);
                    let audio_playing = state.audio_preview.is_playing(item.path());
                    let card = project_asset_card(
                        card_index,
                        item,
                        selected,
                        filter_active,
                        texture.as_deref(),
                        audio_playing,
                        audio_playing
                            .then_some(active_audio_analysis.as_deref())
                            .flatten(),
                    );
                    ignit_ui::spawn_subtree(world, &card, grid_entity);
                }
            }
        }
    }
    rebuild_project_explorer_breadcrumbs(world, state);
    sync_project_explorer_picker(world, state);
    sync_project_explorer_mutation_controls(world, state);
    let mut status = if let Some(error) = index.error() {
        format!("Error: {error}")
    } else if filter_active {
        format!(
            "{} match(es) · {} asset(s)",
            state.project_grid.len(),
            index.entries().len()
        )
    } else {
        format!("{} asset(s)", index.entries().len())
    };
    if let Some(active) = state.audio_preview.active_path() {
        status.push_str(&format!(" · ▶ {active}"));
    }
    set_label(world, PROJECT_EXPLORER_STATUS, &status);
}

fn rebuild_project_explorer_breadcrumbs(world: &mut World, state: &mut EditorAppState) {
    if state.project_breadcrumbs_signature == state.project_folder {
        return;
    }
    state.project_breadcrumbs_signature = state.project_folder.clone();
    let Some(crumbs) = ui_entity(world, PROJECT_EXPLORER_BREADCRUMBS) else {
        return;
    };
    clear_children(world, crumbs);
    let root = project_compact_button(&format!("{PROJECT_EXPLORER_CRUMB_PREFIX}0"), "Assets");
    ignit_ui::spawn_subtree(world, &root, crumbs);
    for (index, segment) in state
        .project_folder
        .split('/')
        .filter(|segment| !segment.is_empty())
        .enumerate()
    {
        let separator =
            UiDocumentNode::new(format!("{PROJECT_EXPLORER_CRUMB_PREFIX}separator_{index}"))
                .layout(
                    UiLayout::row()
                        .width(10.0)
                        .height(28.0)
                        .justify(ignit_ui::UiJustify::Center)
                        .align_items(ignit_ui::UiAlign::Center)
                        .shrink(0.0),
                )
                .child(
                    UiDocumentNode::new(format!(
                        "{PROJECT_EXPLORER_CRUMB_PREFIX}separator_{index}_label"
                    ))
                    .text("›")
                    .style(UiStyle::default().padding_text(UiTextStyle {
                        size: 12.0,
                        wrap: ignit_ui::UiTextWrap::NoWrap,
                        color: UiColor::token("text_muted"),
                        ..Default::default()
                    })),
                );
        ignit_ui::spawn_subtree(world, &separator, crumbs);
        let crumb = project_compact_button(
            &format!("{PROJECT_EXPLORER_CRUMB_PREFIX}{}", index + 1),
            segment,
        );
        ignit_ui::spawn_subtree(world, &crumb, crumbs);
    }
}

fn sync_project_explorer_picker(world: &mut World, state: &EditorAppState) {
    let (visible, label) = match &state.project_picker {
        Some(picker) => (
            true,
            match &picker.target {
                ExplorerPickerTarget::ImportModel => "Pick a glTF model".to_string(),
                ExplorerPickerTarget::TextureChannel { channel, .. } => {
                    format!("Pick a texture for {}", channel_display_name(channel))
                }
            },
        ),
        None => (false, String::new()),
    };
    set_node_visible(world, PROJECT_EXPLORER_PICKER_BAR, visible);
    if visible {
        set_label(world, PROJECT_EXPLORER_PICKER_LABEL, &label);
    }
}

fn set_project_rename_dialog_visible(world: &mut World, visible: bool) {
    let Some(entity) = ui_entity(world, PROJECT_EXPLORER_RENAME_DIALOG) else {
        return;
    };
    let open = world
        .get_component_store::<ignit_ui::UiWidget>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .is_some_and(|widget| matches!(widget.spec, ignit_ui::UiWidgetSpec::Modal { open: true }));
    let style_visible = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .and_then(|style| style.visible)
        .unwrap_or(true);
    if open == visible && style_visible == visible {
        return;
    }
    set_modal_visible(world, PROJECT_EXPLORER_RENAME_DIALOG, visible);
}

fn sync_project_explorer_mutation_controls(world: &mut World, state: &EditorAppState) {
    let rename_open = state.project_rename.is_some();
    set_project_rename_dialog_visible(world, rename_open);
    if let Some(action) = &state.project_rename {
        set_label(
            world,
            PROJECT_EXPLORER_RENAME_LABEL,
            match action {
                ProjectRenameAction::NewFolder { .. } => "New Folder",
                ProjectRenameAction::Rename(_) => "Rename",
            },
        );
    }
}

fn project_folder_index_from_id(id: &str) -> Option<usize> {
    id.strip_prefix(PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX)
        .and_then(|index| index.parse::<usize>().ok())
        .or_else(|| {
            id.strip_prefix(PROJECT_EXPLORER_FOLDER_PREFIX)
                .and_then(|index| index.parse::<usize>().ok())
        })
}

fn close_project_context_menu(world: &mut World, state: &mut EditorAppState) {
    state.project_context_menu = None;
    set_node_visible(world, PROJECT_EXPLORER_CONTEXT_MENU, false);
}

fn close_outliner_context_menu(world: &mut World, state: &mut EditorAppState) {
    state.outliner_context_menu = None;
    set_node_visible(world, OUTLINER_CONTEXT_MENU, false);
}

fn outliner_context_menu_contains(world: &World, pointer: UiPoint) -> bool {
    let Some(entity) = ui_entity(world, OUTLINER_CONTEXT_MENU) else {
        return false;
    };
    world
        .get_component_store::<UiComputed>()
        .and_then(|store| store.get_component(entity.index).copied())
        .is_some_and(|computed| computed.visible && computed.rect.contains(pointer))
}

struct OutlinerMenuInfo {
    is_2d: bool,
    has_selection: bool,
    movable_count: usize,
    can_ungroup: bool,
    can_move_root: bool,
    group_candidates: Vec<(String, String)>,
}

fn outliner_menu_info(world: &World) -> Option<OutlinerMenuInfo> {
    let shell = world.get_resource::<EditorShell>()?;
    let document = shell.active_document()?;
    let selection = shell.selection();
    let selected = selection.ids();
    if let Some(document) = document.as_any().downcast_ref::<Scene2DEditorDocument>() {
        let scene = document.scene();
        let is_group = |id: &str| {
            scene
                .groups
                .iter()
                .any(|group| group.id.as_deref() == Some(id))
        };
        let is_shape = |id: &str| scene.shape(id).is_some();
        let movable_count = selected
            .iter()
            .filter(|id| is_group(id) || is_shape(id))
            .count();
        let can_ungroup = selected.iter().any(|id| is_group(id));
        let can_move_root = selected
            .iter()
            .filter(|id| is_group(id) || is_shape(id))
            .any(|id| scene.parent_of(id).is_some());
        return Some(OutlinerMenuInfo {
            is_2d: true,
            has_selection: !selected.is_empty(),
            movable_count,
            can_ungroup,
            can_move_root,
            group_candidates: document.parent_group_candidates(),
        });
    }
    let document = document.as_any().downcast_ref::<SceneEditorDocument>()?;
    let scene = document.scene();
    let is_group = |id: &str| {
        scene
            .groups
            .iter()
            .any(|group| group.id.as_deref() == Some(id))
    };
    let is_entity = |id: &str| {
        scene
            .entities
            .iter()
            .any(|entity| entity.id.as_deref() == Some(id))
    };
    let is_model = |id: &str| {
        scene
            .models
            .iter()
            .any(|model| model.id.as_deref() == Some(id))
    };
    let movable_count = selected
        .iter()
        .filter(|id| is_group(id) || is_entity(id) || is_model(id))
        .count();
    let can_ungroup = selected.iter().any(|id| is_group(id));
    let can_move_root = selected
        .iter()
        .filter(|id| is_group(id) || is_entity(id) || is_model(id))
        .any(|id| scene.parent_of(id).is_some());
    Some(OutlinerMenuInfo {
        is_2d: false,
        has_selection: !selected.is_empty(),
        movable_count,
        can_ungroup,
        can_move_root,
        group_candidates: document.parent_group_candidates(),
    })
}

fn render_outliner_context_menu(world: &mut World, state: &EditorAppState, pointer: UiPoint) {
    if state.outliner_context_menu.is_none() {
        return;
    }
    let Some(menu_entity) = ui_entity(world, OUTLINER_CONTEXT_MENU) else {
        return;
    };
    clear_children(world, menu_entity);
    let info = outliner_menu_info(world);
    let is_2d = info.as_ref().is_some_and(|info| info.is_2d);
    let mut rows: Vec<(String, String)> = Vec::new();
    rows.push((
        OUTLINER_CONTEXT_ADD.to_string(),
        if is_2d {
            "Add 2D Shape…".to_string()
        } else {
            "Add Shape…".to_string()
        },
    ));
    rows.push((
        OUTLINER_CONTEXT_ADD_GROUP.to_string(),
        "Add Group".to_string(),
    ));
    if let Some(info) = &info {
        if info.movable_count > 0 {
            rows.push((
                OUTLINER_CONTEXT_GROUP.to_string(),
                if info.movable_count > 1 {
                    "Group Together".to_string()
                } else {
                    "Group Selection".to_string()
                },
            ));
        }
        if info.can_ungroup {
            rows.push((OUTLINER_CONTEXT_UNGROUP.to_string(), "Ungroup".to_string()));
        }
        if info.can_move_root {
            rows.push((
                OUTLINER_CONTEXT_MOVE_ROOT.to_string(),
                "Move to Root".to_string(),
            ));
        }
        for (id, label) in &info.group_candidates {
            let text = if label == id {
                format!("Move into {id}")
            } else {
                format!("Move into {id} · {label}")
            };
            rows.push((format!("{OUTLINER_CONTEXT_MOVE_GROUP_PREFIX}{id}"), text));
        }
        if info.has_selection {
            rows.push((
                OUTLINER_CONTEXT_DUPLICATE.to_string(),
                "Duplicate".to_string(),
            ));
            rows.push((OUTLINER_CONTEXT_DELETE.to_string(), "Delete".to_string()));
        }
    }
    let width = rows
        .iter()
        .map(|(_, label)| {
            label.chars().count() as f32 * PROJECT_EXPLORER_CONTEXT_CHAR_WIDTH
                + PROJECT_EXPLORER_CONTEXT_CHROME_WIDTH
        })
        .fold(OUTLINER_CONTEXT_MIN_WIDTH, f32::max)
        .min(OUTLINER_CONTEXT_MAX_WIDTH);
    let height = PROJECT_EXPLORER_CONTEXT_PADDING * 2.0
        + rows.len() as f32 * PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT
        + rows.len().saturating_sub(1) as f32 * PROJECT_EXPLORER_CONTEXT_GAP;
    for (id, label) in rows {
        let row = context_menu_item(&id, &label);
        ignit_ui::spawn_subtree(world, &row, menu_entity);
    }
    let view_size = ui_entity(world, ROOT)
        .and_then(|entity| {
            let store = world.get_component_store::<UiComputed>()?;
            let computed = store.get_component(entity.index)?;
            Some((
                computed.rect.x,
                computed.rect.y,
                computed.rect.width,
                computed.rect.height,
            ))
        })
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));
    let x = (pointer.x - view_size.0)
        .min((view_size.2 - width - 4.0).max(4.0))
        .max(4.0)
        + view_size.0;
    let y = (pointer.y - view_size.1)
        .min((view_size.3 - height - 4.0).max(4.0))
        .max(4.0)
        + view_size.1;
    set_overlay_layout(world, OUTLINER_CONTEXT_MENU, x, y, width, height);
    set_node_visible(world, OUTLINER_CONTEXT_MENU, true);
}

fn update_outliner_context_menu(
    world: &mut World,
    state: &mut EditorAppState,
    input: &UiInputState,
) {
    let pointer = input.pointer;
    if input.secondary_pressed {
        if outliner_context_menu_contains(world, pointer) {
            close_outliner_context_menu(world, state);
            return;
        }
        let hit = ignit_ui::hit_test(world, pointer);
        let mut target = None;
        let mut inside = false;
        if let Some(hit) = &hit {
            let row_from_id = |id: &str| {
                id.strip_prefix(OUTLINER_PREFIX)
                    .and_then(|raw| raw.parse::<usize>().ok())
                    .or_else(|| {
                        id.strip_prefix(OUTLINER_TOGGLE_PREFIX)
                            .and_then(|raw| raw.parse::<usize>().ok())
                    })
                    .and_then(|index| state.outliner_map.get(index).cloned())
            };
            if let Some(node) = row_from_id(hit.id.as_str()) {
                let already_selected = world
                    .get_resource::<EditorShell>()
                    .is_some_and(|shell| shell.selection().contains(&node));
                if !already_selected {
                    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
                        shell.commit_pending("Select");
                        shell.select(Selection::single(node.clone()));
                    }
                    state.outliner_anchor = Some(node.clone());
                    state.outliner_selection = Selection::none();
                    state.inspector_signature.clear();
                    state.status = format!("Selected {node}");
                }
                target = Some(node);
                inside = true;
            } else if matches!(
                hit.id.as_str(),
                OUTLINER | OUTLINER_FRAME | OUTLINER_BODY | OUTLINER_LIST | OUTLINER_OUTER_SCROLL
            ) && ui_entity(world, OUTLINER)
                .is_some_and(|panel| ui_ancestor_or_self(world, panel, hit.entity))
            {
                inside = true;
            }
        }
        if inside {
            state.outliner_context_menu = Some(OutlinerContextMenu { target });
            render_outliner_context_menu(world, state, pointer);
        } else {
            close_outliner_context_menu(world, state);
        }
        return;
    }
    if state.outliner_context_menu.is_some()
        && input.primary_pressed
        && !outliner_context_menu_contains(world, pointer)
    {
        close_outliner_context_menu(world, state);
    }
}

fn project_context_menu_contains(world: &World, pointer: UiPoint) -> bool {
    let Some(entity) = ui_entity(world, PROJECT_EXPLORER_CONTEXT_MENU) else {
        return false;
    };
    world
        .get_component_store::<UiComputed>()
        .and_then(|store| store.get_component(entity.index).copied())
        .is_some_and(|computed| computed.visible && computed.rect.contains(pointer))
}

fn render_project_context_menu(world: &mut World, state: &EditorAppState, pointer: UiPoint) {
    let Some(menu) = state.project_context_menu.clone() else {
        return;
    };
    let Some(menu_entity) = ui_entity(world, PROJECT_EXPLORER_CONTEXT_MENU) else {
        return;
    };
    clear_children(world, menu_entity);
    let openable = menu.target.as_ref().is_some_and(|target| {
        state
            .project_assets
            .entries()
            .iter()
            .find(|entry| entry.path == *target)
            .is_some_and(|entry| matches!(entry.kind, AssetKind::Scene | AssetKind::UiDocument))
    });
    let mut rows = Vec::new();
    if openable {
        rows.push((PROJECT_EXPLORER_CONTEXT_OPEN, "Open"));
    }
    rows.push((PROJECT_EXPLORER_CONTEXT_NEW_FOLDER, "New Folder"));
    if menu.target.is_some() {
        rows.push((PROJECT_EXPLORER_CONTEXT_RENAME, "Rename"));
        rows.push((PROJECT_EXPLORER_CONTEXT_DELETE, "Delete"));
        rows.push((PROJECT_EXPLORER_CONTEXT_CUT, "Cut"));
        rows.push((PROJECT_EXPLORER_CONTEXT_COPY, "Copy"));
    }
    if state.project_clipboard.is_some() {
        rows.push((PROJECT_EXPLORER_CONTEXT_PASTE, "Paste"));
    }
    let width = rows
        .iter()
        .map(|(_, label)| {
            label.chars().count() as f32 * PROJECT_EXPLORER_CONTEXT_CHAR_WIDTH
                + PROJECT_EXPLORER_CONTEXT_CHROME_WIDTH
        })
        .fold(PROJECT_EXPLORER_CONTEXT_MIN_WIDTH, f32::max)
        .min(PROJECT_EXPLORER_CONTEXT_MAX_WIDTH);
    let height = PROJECT_EXPLORER_CONTEXT_PADDING * 2.0
        + rows.len() as f32 * PROJECT_EXPLORER_CONTEXT_ITEM_HEIGHT
        + rows.len().saturating_sub(1) as f32 * PROJECT_EXPLORER_CONTEXT_GAP;
    for (id, label) in rows {
        let row = project_context_menu_item(id, label);
        ignit_ui::spawn_subtree(world, &row, menu_entity);
    }
    let view_size = ui_entity(world, ROOT)
        .and_then(|entity| {
            let store = world.get_component_store::<UiComputed>()?;
            let computed = store.get_component(entity.index)?;
            Some((
                computed.rect.x,
                computed.rect.y,
                computed.rect.width,
                computed.rect.height,
            ))
        })
        .unwrap_or((0.0, 0.0, 1440.0, 900.0));
    let x = (pointer.x - view_size.0)
        .min((view_size.2 - width - 4.0).max(4.0))
        .max(4.0)
        + view_size.0;
    let y = (pointer.y - view_size.1)
        .min((view_size.3 - height - 4.0).max(4.0))
        .max(4.0)
        + view_size.1;
    set_overlay_layout(world, PROJECT_EXPLORER_CONTEXT_MENU, x, y, width, height);
    set_node_visible(world, PROJECT_EXPLORER_CONTEXT_MENU, true);
}

fn update_project_context_menu(
    world: &mut World,
    state: &mut EditorAppState,
    input: &UiInputState,
) {
    let pointer = input.pointer;
    if input.secondary_pressed {
        if project_context_menu_contains(world, pointer) {
            close_project_context_menu(world, state);
            return;
        }
        if state.project_drag.as_ref().is_some_and(|drag| drag.active)
            || !state.project_assets.catalog().can_mutate()
        {
            close_project_context_menu(world, state);
            return;
        }
        let hit = ignit_ui::hit_test(world, pointer);
        let mut chosen = None;
        if let Some(hit) = &hit {
            if let Some(index) = hit
                .id
                .as_str()
                .strip_prefix(PROJECT_EXPLORER_CARD_PREFIX)
                .and_then(|index| index.parse::<usize>().ok())
            {
                if let Some(item) = state.project_grid.get(index).cloned() {
                    let path = item.path().to_string();
                    state.project_selected = Some(path.clone());
                    let folder = if item.is_folder() {
                        path.clone()
                    } else {
                        state.project_folder.clone()
                    };
                    chosen = Some(ProjectContextMenu {
                        folder,
                        target: Some(path),
                    });
                }
            } else if let Some(index) = project_folder_index_from_id(hit.id.as_str()) {
                if let Some(folder) = state.project_folders.get(index).cloned() {
                    let target = if folder.path.is_empty() {
                        None
                    } else {
                        state.project_selected = Some(folder.path.clone());
                        Some(folder.path.clone())
                    };
                    chosen = Some(ProjectContextMenu {
                        folder: folder.path,
                        target,
                    });
                }
            } else if let Some(explorer) = ui_entity(world, PROJECT_EXPLORER)
                && ui_ancestor_or_self(world, explorer, hit.entity)
            {
                state.project_selected = None;
                chosen = Some(ProjectContextMenu {
                    folder: state.project_folder.clone(),
                    target: None,
                });
            }
        }
        if let Some(menu) = chosen {
            state.project_context_menu = Some(menu);
            render_project_context_menu(world, state, pointer);
        } else {
            close_project_context_menu(world, state);
        }
        return;
    }
    if state.project_context_menu.is_some()
        && input.primary_pressed
        && !project_context_menu_contains(world, pointer)
    {
        close_project_context_menu(world, state);
    }
}

fn channel_display_name(channel: &str) -> &'static str {
    match channel {
        "base_color" => "Base colour",
        "metallic" => "Metallic",
        "roughness" => "Roughness",
        "normal" => "Normal",
        "occlusion" => "Occlusion",
        "emissive" => "Emissive",
        "alpha" => "Alpha",
        _ => "Texture",
    }
}

fn stop_audio_preview_entry(world: &mut World, preview: AudioPreview) {
    send_preview_stop(world, preview.entity);
    world.despawn_entity(&preview.entity);
}

fn stop_audio_preview(world: &mut World, state: &mut EditorAppState) -> bool {
    if let Some(preview) = state.audio_preview.stop() {
        stop_audio_preview_entry(world, preview);
        set_inspection_preview(world, None);
        true
    } else {
        false
    }
}

fn toggle_audio_preview(world: &mut World, state: &mut EditorAppState, path: &str) {
    if state.audio_preview.is_playing(path) {
        stop_audio_preview(world, state);
        state.status = format!("Stopped audio preview: {path}");
        return;
    }
    stop_audio_preview(world, state);
    if !audio_events_available(world) {
        state.status = "Audio preview unavailable: audio module is not registered".to_string();
        return;
    }
    let entity = world.spawn_entity();
    let _ = state.audio_preview.start(path, entity);
    set_inspection_preview(world, Some(path));
    send_preview_play(world, path, entity);
    state.status = format!("Playing {path} (click again to stop)");
}

fn navigate_project_folder(world: &mut World, state: &mut EditorAppState, folder: &str) {
    close_project_context_menu(world, state);
    state.project_folder = folder.trim_matches('/').to_string();
    state.project_selected = None;
    state.project_filter.clear();
    state.last_explorer_click = None;
    state.project_rename = None;
    set_project_rename_dialog_visible(world, false);
    set_text_field_value(world, PROJECT_EXPLORER_SEARCH, "");
    ignit_ui::blur(world);
}

fn handle_project_explorer_action(world: &mut World, state: &mut EditorAppState, id: &str) -> bool {
    if let Some(index) = id.strip_prefix(PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX)
        && let Ok(index) = index.parse::<usize>()
    {
        if let Some(folder) = state.project_folders.get(index) {
            let path = folder.path.clone();
            if !state.project_collapsed.remove(&path) {
                state.project_collapsed.insert(path);
            }
            state.project_items_signature.clear();
        }
        return true;
    }
    if let Some(index) = id.strip_prefix(PROJECT_EXPLORER_FOLDER_PREFIX)
        && let Ok(index) = index.parse::<usize>()
    {
        if let Some(folder) = state.project_folders.get(index).cloned() {
            navigate_project_folder(world, state, &folder.path);
            state.status = format!(
                "Opened {}",
                if folder.path.is_empty() {
                    "Assets"
                } else {
                    folder.path.as_str()
                }
            );
        }
        return true;
    }
    if let Some(index) = id.strip_prefix(PROJECT_EXPLORER_CARD_PREFIX)
        && let Ok(index) = index.parse::<usize>()
    {
        let Some(item) = state.project_grid.get(index).cloned() else {
            return true;
        };
        let path = item.path().to_string();
        let kind = item.kind();
        if let Some(picker) = state.project_picker.clone() {
            let Some(kind) = kind else {
                state.status = format!("Pick a {} file, not a folder", picker.kind.label());
                return true;
            };
            if kind != picker.kind {
                state.status = format!("Pick a {} asset", picker.kind.label());
                return true;
            }
            handle_explorer_pick(world, state, &picker, &path);
            state.last_explorer_click = None;
            return true;
        }
        let now = Instant::now();
        let double_click = state
            .last_explorer_click
            .as_ref()
            .is_some_and(|(last, at)| {
                last == &path && now.duration_since(*at) <= Duration::from_millis(350)
            });
        state.last_explorer_click = Some((path.clone(), now));
        state.project_selected = Some(path.clone());
        if item.is_folder() {
            if double_click {
                navigate_project_folder(world, state, &path);
                state.status = format!("Opened {path}");
            } else {
                state.status = format!("Selected folder {path}");
            }
            return true;
        }
        let kind = kind.unwrap_or(AssetKind::Other);
        if kind == AssetKind::Audio {
            toggle_audio_preview(world, state, &path);
            return true;
        }
        state.status = format!("Selected {path} ({})", kind.label());
        if double_click {
            match kind {
                AssetKind::Model => import_model_from_explorer(world, state, &path),
                AssetKind::Scene | AssetKind::UiDocument => {
                    open_document_from_explorer(world, state, &path);
                }
                _ => {}
            }
        }
        return true;
    }
    if let Some(index) = id.strip_prefix(PROJECT_EXPLORER_CRUMB_PREFIX)
        && let Ok(index) = index.parse::<usize>()
    {
        let segments: Vec<&str> = state
            .project_folder
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect();
        let folder = segments[..index.min(segments.len())].join("/");
        navigate_project_folder(world, state, &folder);
        state.status = format!(
            "Opened {}",
            if folder.is_empty() {
                "Assets"
            } else {
                folder.as_str()
            }
        );
        return true;
    }
    match id {
        PROJECT_EXPLORER_CONTEXT_OPEN => {
            let Some(path) = project_context_menu_target(state) else {
                state.status = "Select a scene or UI document to open".to_string();
                return true;
            };
            close_project_context_menu(world, state);
            state.project_selected = Some(path.clone());
            open_document_from_explorer(world, state, &path);
            true
        }
        PROJECT_EXPLORER_SEARCH_CLEAR => {
            state.project_filter.clear();
            state.project_selected = None;
            set_text_field_value(world, PROJECT_EXPLORER_SEARCH, "");
            ignit_ui::blur(world);
            true
        }
        PROJECT_EXPLORER_REFRESH => {
            cancel_project_rename(world, state);
            let count = refresh_project_assets_manual(state);
            state.status = format!("Refreshed {count} asset(s)");
            ignit_ui::blur(world);
            true
        }
        PROJECT_EXPLORER_CONTEXT_NEW_FOLDER => {
            let folder = state
                .project_context_menu
                .as_ref()
                .map(|menu| menu.folder.clone())
                .unwrap_or_else(|| state.project_folder.clone());
            close_project_context_menu(world, state);
            begin_project_rename(world, state, ProjectRenameAction::NewFolder { folder });
            true
        }
        PROJECT_EXPLORER_CONTEXT_RENAME => {
            let Some(path) = project_context_menu_target(state) else {
                state.status = "Select a file or folder to rename".to_string();
                return true;
            };
            close_project_context_menu(world, state);
            begin_project_rename(world, state, ProjectRenameAction::Rename(path));
            true
        }
        PROJECT_EXPLORER_CONTEXT_DELETE => {
            let Some(path) = project_context_menu_target(state) else {
                state.status = "Select a file or folder to delete".to_string();
                return true;
            };
            close_project_context_menu(world, state);
            state.project_selected = Some(path);
            delete_selected_asset(world, state);
            true
        }
        PROJECT_EXPLORER_CONTEXT_CUT => {
            let Some(path) = project_context_menu_target(state) else {
                state.status = "Select a file or folder to cut".to_string();
                return true;
            };
            close_project_context_menu(world, state);
            state.project_selected = Some(path);
            cut_selected_asset(state);
            true
        }
        PROJECT_EXPLORER_CONTEXT_COPY => {
            let Some(path) = project_context_menu_target(state) else {
                state.status = "Select a file or folder to copy".to_string();
                return true;
            };
            close_project_context_menu(world, state);
            state.project_selected = Some(path);
            copy_selected_asset(state);
            true
        }
        PROJECT_EXPLORER_CONTEXT_PASTE => {
            let folder = state
                .project_context_menu
                .as_ref()
                .map(|menu| menu.folder.clone())
                .unwrap_or_else(|| state.project_folder.clone());
            close_project_context_menu(world, state);
            paste_clipboard_asset_into(state, folder);
            true
        }
        PROJECT_EXPLORER_RENAME_CONFIRM => {
            submit_project_rename(world, state);
            true
        }
        PROJECT_EXPLORER_RENAME_CANCEL => {
            cancel_project_rename(world, state);
            state.status = "Rename cancelled".to_string();
            true
        }
        PROJECT_EXPLORER_PICKER_CANCEL => {
            state.project_picker = None;
            state.status = "Picker cancelled".to_string();
            true
        }
        _ => false,
    }
}

fn project_context_menu_target(state: &EditorAppState) -> Option<String> {
    state
        .project_context_menu
        .as_ref()
        .and_then(|menu| menu.target.clone())
        .or_else(|| state.project_selected.clone())
}

fn cancel_project_rename(world: &mut World, state: &mut EditorAppState) {
    if state.project_rename.take().is_some() {
        set_text_field_value(world, PROJECT_EXPLORER_RENAME_INPUT, "");
        set_project_rename_dialog_visible(world, false);
        ignit_ui::blur(world);
    }
}

fn project_rename_input_value(world: &World) -> String {
    ui_entity(world, PROJECT_EXPLORER_RENAME_INPUT).map_or_else(String::new, |entity| {
        world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(entity.index)
                    .and_then(|widget| match &widget.spec {
                        ignit_ui::UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
                        _ => None,
                    })
            })
            .unwrap_or_default()
    })
}

fn begin_project_rename(
    world: &mut World,
    state: &mut EditorAppState,
    action: ProjectRenameAction,
) {
    if !state.project_assets.catalog().can_mutate() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    let initial = match &action {
        ProjectRenameAction::NewFolder { .. } => "New Folder".to_string(),
        ProjectRenameAction::Rename(path) => {
            path.rsplit('/').next().unwrap_or(path.as_str()).to_string()
        }
    };
    state.status = match &action {
        ProjectRenameAction::NewFolder { .. } => "Enter a name for the new folder".to_string(),
        ProjectRenameAction::Rename(path) => format!("Rename {path}"),
    };
    state.project_rename = Some(action);
    set_text_field_value(world, PROJECT_EXPLORER_RENAME_INPUT, &initial);
    sync_project_explorer_mutation_controls(world, state);
    if let Some(entity) = ui_entity(world, PROJECT_EXPLORER_RENAME_INPUT) {
        ignit_ui::focus_entity(world, entity);
    }
}

fn submit_project_rename(world: &mut World, state: &mut EditorAppState) {
    let Some(action) = state.project_rename.clone() else {
        return;
    };
    let name = project_rename_input_value(world);
    let Ok(manager) = ignit_file_manager::FileManager::global() else {
        state.status = "Asset file manager is unavailable".to_string();
        return;
    };
    if !manager.asset_mutations_supported() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    match action {
        ProjectRenameAction::NewFolder { folder } => {
            match create_asset_folder(manager, &folder, &name) {
                Ok(path) => {
                    state.project_rename = None;
                    state.project_folder = folder;
                    state.project_selected = Some(path.clone());
                    set_text_field_value(world, PROJECT_EXPLORER_RENAME_INPUT, "");
                    set_project_rename_dialog_visible(world, false);
                    ignit_ui::blur(world);
                    refresh_project_assets_manual(state);
                    state.status = format!("Created folder {path}");
                }
                Err(error) => state.status = error,
            }
        }
        ProjectRenameAction::Rename(path) => match rename_asset_path(manager, &path, &name) {
            Ok(destination) => {
                let was_folder = !state.project_assets.contains(&path);
                state.project_rename = None;
                set_text_field_value(world, PROJECT_EXPLORER_RENAME_INPUT, "");
                set_project_rename_dialog_visible(world, false);
                ignit_ui::blur(world);
                state.project_selected = Some(destination.clone());
                if was_folder {
                    if state.project_folder == path {
                        state.project_folder = destination.clone();
                    } else if let Some(rest) =
                        state.project_folder.strip_prefix(&format!("{path}/"))
                    {
                        state.project_folder = format!("{destination}/{rest}");
                    }
                    state.project_collapsed = state
                        .project_collapsed
                        .drain()
                        .map(|folder| rebase_asset_path(&folder, &path, &destination))
                        .collect();
                    if let Some(clipboard) = &mut state.project_clipboard {
                        clipboard.path = rebase_asset_path(&clipboard.path, &path, &destination);
                    }
                }
                refresh_project_assets_manual(state);
                state.status = format!("Renamed {path} to {destination}");
            }
            Err(error) => state.status = error,
        },
    }
}

fn rebase_asset_path(path: &str, from: &str, to: &str) -> String {
    if path == from {
        to.to_string()
    } else if let Some(rest) = path.strip_prefix(&format!("{from}/")) {
        format!("{to}/{rest}")
    } else {
        path.to_string()
    }
}

fn delete_selected_asset(world: &mut World, state: &mut EditorAppState) {
    let Some(path) = state.project_selected.clone() else {
        state.status = "Select a file or folder to delete".to_string();
        return;
    };
    let Ok(manager) = ignit_file_manager::FileManager::global() else {
        state.status = "Asset file manager is unavailable".to_string();
        return;
    };
    if !manager.asset_mutations_supported() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    match delete_asset_path(manager, &path) {
        Ok(()) => {
            state.project_selected = None;
            if state.project_folder == path || state.project_folder.starts_with(&format!("{path}/"))
            {
                state.project_folder = path
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_default();
            }
            state
                .project_collapsed
                .retain(|folder| folder != &path && !folder.starts_with(&format!("{path}/")));
            if state.project_clipboard.as_ref().is_some_and(|clipboard| {
                clipboard.path == path || clipboard.path.starts_with(&format!("{path}/"))
            }) {
                state.project_clipboard = None;
            }
            state.project_rename = None;
            set_project_rename_dialog_visible(world, false);
            refresh_project_assets_manual(state);
            state.status = format!("Deleted {path}");
        }
        Err(error) => state.status = error,
    }
}

fn cut_selected_asset(state: &mut EditorAppState) {
    if !state.project_assets.catalog().can_mutate() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    let Some(path) = state.project_selected.clone() else {
        state.status = "Select a file or folder to cut".to_string();
        return;
    };
    state.project_clipboard = Some(ProjectClipboard {
        path: path.clone(),
        mode: ProjectClipboardMode::Cut,
    });
    state.status = format!("Cut {path}; right-click a folder and choose Paste");
}

fn copy_selected_asset(state: &mut EditorAppState) {
    if !state.project_assets.catalog().can_mutate() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    let Some(path) = state.project_selected.clone() else {
        state.status = "Select a file or folder to copy".to_string();
        return;
    };
    state.project_clipboard = Some(ProjectClipboard {
        path: path.clone(),
        mode: ProjectClipboardMode::Copy,
    });
    state.status = format!("Copied {path}; right-click a folder and choose Paste");
}

fn paste_clipboard_asset_into(state: &mut EditorAppState, folder: String) {
    let Some(clipboard) = state.project_clipboard.clone() else {
        state.status = "Nothing to paste".to_string();
        return;
    };
    let Ok(manager) = ignit_file_manager::FileManager::global() else {
        state.status = "Asset file manager is unavailable".to_string();
        return;
    };
    if !manager.asset_mutations_supported() {
        state.status = "Asset editing is read-only on this platform".to_string();
        return;
    }
    let result = match clipboard.mode {
        ProjectClipboardMode::Cut => move_asset_path(manager, &clipboard.path, &folder),
        ProjectClipboardMode::Copy => copy_asset_path(manager, &clipboard.path, &folder),
    };
    match result {
        Ok(destination) => {
            if clipboard.mode == ProjectClipboardMode::Cut {
                let was_folder = !state.project_assets.contains(&clipboard.path);
                if was_folder {
                    state.project_collapsed = state
                        .project_collapsed
                        .drain()
                        .map(|folder| rebase_asset_path(&folder, &clipboard.path, &destination))
                        .collect();
                }
                state.project_clipboard = None;
            }
            state.project_folder = folder;
            state.project_selected = Some(destination.clone());
            refresh_project_assets_manual(state);
            state.status = match clipboard.mode {
                ProjectClipboardMode::Cut => {
                    format!("Moved {} to {destination}", clipboard.path)
                }
                ProjectClipboardMode::Copy => {
                    format!("Copied {} to {destination}", clipboard.path)
                }
            };
        }
        Err(error) => state.status = error,
    }
}

fn open_document_from_explorer(world: &mut World, state: &mut EditorAppState, path: &str) {
    if let Err(error) = open_document_from_path(world, state, path) {
        state.status = format!("Could not open {path}: {error}");
        notify(
            world,
            UiNotificationSeverity::Warning,
            "Document open failed",
            format!("{path}: {error}"),
            "editor-document-open",
        );
    }
}

fn import_model_from_explorer(world: &mut World, state: &mut EditorAppState, path: &str) {
    if let Err(error) = import_model_from_path(world, state, path, None, None) {
        state.status = error.clone();
        notify(
            world,
            UiNotificationSeverity::Warning,
            "Model import failed",
            error,
            "editor-model-import",
        );
    }
}

fn handle_explorer_pick(
    world: &mut World,
    state: &mut EditorAppState,
    picker: &ExplorerPicker,
    path: &str,
) {
    match &picker.target {
        ExplorerPickerTarget::ImportModel => {
            if let Some(index) = state
                .preview_import_assets
                .iter()
                .position(|asset| asset == path)
            {
                state.preview_import_index = index;
                state.preview_import_assets_signature.clear();
                state.project_picker = None;
                state.status = format!("Selected {path}");
            } else {
                state.status = format!("{path} is not in the model list");
            }
        }
        ExplorerPickerTarget::TextureChannel { prefix, channel } => {
            match assign_texture_to_channel(world, state, prefix, channel, path) {
                Ok(()) => {
                    state.project_picker = None;
                    state.status = format!("Assigned {path} to {}", channel_display_name(channel));
                }
                Err(error) => state.status = error,
            }
        }
    }
}

fn start_model_picker(world: &mut World, state: &mut EditorAppState) {
    state.project_picker = Some(ExplorerPicker {
        target: ExplorerPickerTarget::ImportModel,
        kind: AssetKind::Model,
    });
    focus_dock_window(world, PROJECT_EXPLORER);
    state.status = "Pick a glTF model in Project Explorer".to_string();
}

fn start_texture_picker(
    world: &mut World,
    state: &mut EditorAppState,
    prefix: &'static str,
    channel: &str,
) {
    state.project_picker = Some(ExplorerPicker {
        target: ExplorerPickerTarget::TextureChannel {
            prefix,
            channel: channel.to_string(),
        },
        kind: AssetKind::Texture,
    });
    focus_dock_window(world, PROJECT_EXPLORER);
    state.status = format!(
        "Pick a texture for {} in Project Explorer",
        channel_display_name(channel)
    );
}

fn parse_channel_browse_id(id: &str) -> Option<(&'static str, String)> {
    for prefix in [PREVIEW_CHANNEL_PREFIX, ADD_CHANNEL_PREFIX] {
        let Some(rest) = id.strip_prefix(prefix) else {
            continue;
        };
        let Some((channel, action)) = parse_channel_field(rest) else {
            continue;
        };
        if action != "browse" || !TEXTURE_CHANNELS.contains(&channel) {
            continue;
        }
        return Some((
            if prefix == PREVIEW_CHANNEL_PREFIX {
                PREVIEW_CHANNEL_PREFIX
            } else {
                ADD_CHANNEL_PREFIX
            },
            channel.to_string(),
        ));
    }
    None
}

fn assign_texture_to_channel(
    world: &mut World,
    state: &mut EditorAppState,
    prefix: &str,
    channel: &str,
    path: &str,
) -> Result<(), String> {
    if !TEXTURE_CHANNELS.contains(&channel) {
        return Err(format!(
            "'{}' cannot take a texture",
            channel_display_name(channel)
        ));
    }
    if prefix == PREVIEW_CHANNEL_PREFIX {
        if edit_selected_material_override(world, state, |updated, snapshot| {
            apply_channel_override_edit(
                updated,
                snapshot,
                channel,
                "texture",
                "0",
                Some(path.to_string()),
            );
        }) {
            state.preview_materials_signature.clear();
            Ok(())
        } else {
            Err(state.status.clone())
        }
    } else if prefix == ADD_CHANNEL_PREFIX {
        let snapshot = draft_material_snapshot();
        let mut updated = std::mem::take(&mut state.add_material);
        apply_channel_override_edit(
            &mut updated,
            &snapshot,
            channel,
            "texture",
            "0",
            Some(path.to_string()),
        );
        state.add_material = updated;
        Ok(())
    } else {
        Err(format!("unknown material editor '{prefix}'"))
    }
}

fn has_any_selection(world: &World, state: &EditorAppState) -> bool {
    state.project_selected.is_some()
        || world
            .get_resource::<EditorShell>()
            .is_some_and(|shell| shell.selection().primary().is_some())
}

fn deselect_all(world: &mut World, state: &mut EditorAppState) {
    if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
        shell.commit_pending("Deselect");
        shell.select(Selection::none());
    }
    state.project_selected = None;
    state.project_picker = None;
    stop_audio_preview(world, state);
    state.preview_selected_material = 0;
    state.outliner_selection = Selection::none();
    state.outliner_anchor = None;
    state.inspector_signature.clear();
    state.scene_view.set_isolated(None);
    state.status = "Deselected".to_string();
    ignit_ui::blur(world);
}

fn show_project_explorer(world: &mut World, state: &mut EditorAppState) {
    focus_dock_window_on(world, PROJECT_EXPLORER, UiDockSide::Bottom);
    state.status = "Project Explorer".to_string();
}

fn handle_explorer_press(state: &mut EditorAppState, events: &[UiEvent], input: &UiInputState) {
    for event in events {
        let UiEvent::Press { id, .. } = event else {
            continue;
        };
        let Some(index) = id
            .as_str()
            .strip_prefix(PROJECT_EXPLORER_CARD_PREFIX)
            .and_then(|index| index.parse::<usize>().ok())
        else {
            continue;
        };
        if let Some(ProjectExplorerItem::File(entry)) = state.project_grid.get(index) {
            state.project_drag = Some(AssetDrag {
                path: entry.path.clone(),
                kind: entry.kind,
                start: input.pointer,
                active: false,
            });
        }
    }
}

fn channel_target_from_ui_id(id: &str) -> Option<(&'static str, String)> {
    for prefix in [PREVIEW_CHANNEL_PREFIX, ADD_CHANNEL_PREFIX] {
        let Some(rest) = id.strip_prefix(prefix) else {
            continue;
        };
        let Some((channel, _)) = parse_channel_field(rest) else {
            continue;
        };
        return Some((
            if prefix == PREVIEW_CHANNEL_PREFIX {
                PREVIEW_CHANNEL_PREFIX
            } else {
                ADD_CHANNEL_PREFIX
            },
            channel.to_string(),
        ));
    }
    None
}

fn pointer_over_scene_viewport(world: &World, pointer: UiPoint) -> bool {
    let Some(rect) = viewport_rect(world) else {
        return false;
    };
    if !rect.contains(pointer) {
        return false;
    }
    if ignit_ui::window_at(world, pointer).is_some() {
        return false;
    }
    if let Some(hit) = ignit_ui::hit_test(world, pointer) {
        for id in [
            OBJECT_SETTINGS,
            TRANSFORM_TOOLBAR,
            ORIENTATION_TOOLBAR,
            PHYSICS_TOOLBAR,
            TRANSFORM_HUD,
            TRANSFORM_TOOLTIP,
            VIEWPORT_TABS,
        ] {
            if let Some(overlay) = ui_entity(world, id)
                && ui_ancestor_or_self(world, overlay, hit.entity)
            {
                return false;
            }
        }
    }
    true
}

fn detected_drop_target(world: &World, pointer: UiPoint) -> DetectedDropTarget {
    if let Some(hit) = ignit_ui::hit_test(world, pointer) {
        if let Some((prefix, channel)) = channel_target_from_ui_id(hit.id.as_str()) {
            return DetectedDropTarget {
                kind: DropTargetKind::MaterialChannel {
                    channel: channel.clone(),
                },
                channel_context: Some((prefix, channel)),
            };
        }
        if let Some(preview) = ui_entity(world, MODEL_PREVIEW)
            && ui_ancestor_or_self(world, preview, hit.entity)
        {
            return DetectedDropTarget {
                kind: DropTargetKind::MaterialPreview,
                channel_context: None,
            };
        }
    }
    if pointer_over_scene_viewport(world, pointer) {
        return DetectedDropTarget {
            kind: DropTargetKind::Viewport,
            channel_context: None,
        };
    }
    DetectedDropTarget {
        kind: DropTargetKind::None,
        channel_context: None,
    }
}

fn perform_asset_drop(
    world: &mut World,
    state: &mut EditorAppState,
    drag: &AssetDrag,
    detected: &DetectedDropTarget,
    pointer: UiPoint,
) {
    match resolve_drop(drag.kind, detected.kind.clone()) {
        DropAction::ImportModel => {
            if !matches!(active_center(world), CenterDocument::Scene { .. }) {
                state.status = "Open a scene document to import a model".to_string();
                return;
            }
            let target = viewport_rect(world)
                .filter(|rect| rect.contains(pointer))
                .map(|rect| state.scene_view.placement_target_at(world, &rect, pointer));
            if let Err(error) = import_model_from_path(world, state, &drag.path, None, target) {
                state.status = error.clone();
                notify(
                    world,
                    UiNotificationSeverity::Warning,
                    "Model import failed",
                    error,
                    "editor-model-import",
                );
            }
        }
        DropAction::AssignTexture { channel } => {
            let result = if let Some((prefix, target_channel)) = &detected.channel_context {
                if target_channel == &channel {
                    assign_texture_to_channel(world, state, prefix, &channel, &drag.path)
                } else {
                    Err("Drop target does not accept this texture".to_string())
                }
            } else {
                assign_texture_to_channel(
                    world,
                    state,
                    PREVIEW_CHANNEL_PREFIX,
                    &channel,
                    &drag.path,
                )
            };
            match result {
                Ok(()) => {
                    state.status = format!(
                        "Assigned {} to {}",
                        drag.path,
                        channel_display_name(&channel)
                    );
                }
                Err(error) => state.status = error,
            }
        }
        DropAction::AddSceneLayer => match add_scene_layer_from_path(world, state, &drag.path) {
            Ok(()) => {
                state.status = format!("Added {} as a scene layer", drag.path);
            }
            Err(error) => {
                state.status = error.clone();
                notify(
                    world,
                    UiNotificationSeverity::Warning,
                    "Scene layer not added",
                    error,
                    "editor-scene-layer",
                );
            }
        },
        DropAction::Rejected(message) => state.status = message,
    }
}

fn add_scene_layer_from_path(
    world: &mut World,
    state: &mut EditorAppState,
    path: &str,
) -> Result<(), String> {
    if !matches!(
        active_document_mode(world),
        Some(EditorDocumentMode::Scene3d | EditorDocumentMode::Scene2d)
    ) {
        return Err("Open a 3D or 2D scene to add layers".to_string());
    }
    let active_mode = active_document_mode(world);
    let owner_path = active_document_path(world);
    let source = editor_scene_source(owner_path.as_deref());
    let text = source
        .read_scene_source(path)
        .map_err(|error| format!("cannot add '{path}' as a layer: {error}"))?;
    let document = SceneDocument::from_source_for_path(&text, path)
        .map_err(|error| format!("cannot add '{path}' as a layer: {error}"))?;
    match document.kind() {
        SceneKind::Ui => {}
        SceneKind::Scene3D if active_mode == Some(EditorDocumentMode::Scene3d) => {}
        SceneKind::Scene3D => {
            return Err(format!("'{path}' is a 3D scene; add it to a 3D scene tab"));
        }
        SceneKind::Scene2D
            if matches!(
                active_mode,
                Some(EditorDocumentMode::Scene2d | EditorDocumentMode::Scene3d)
            ) => {}
        SceneKind::Scene2D => {
            return Err(format!(
                "'{path}' is a 2D scene; add it to a 2D or 3D scene tab"
            ));
        }
    }
    let Some(mut shell) = world.get_resource_mut::<EditorShell>() else {
        return Err("editor shell missing".to_string());
    };
    shell.begin_edit();
    let result = shell
        .active_document_mut()
        .ok_or_else(|| "no active document".to_string())
        .and_then(|document| {
            if let Some(scene) = document.as_any_mut().downcast_mut::<SceneEditorDocument>() {
                scene.add_layer(path).map(|_| ())
            } else if let Some(scene) = document
                .as_any_mut()
                .downcast_mut::<Scene2DEditorDocument>()
            {
                scene.add_layer(path).map(|_| ())
            } else {
                Err("active document cannot hold scene layers".to_string())
            }
        });
    if result.is_err() {
        shell.cancel_edit();
    } else {
        shell.commit_pending("Add scene layer");
    }
    drop(shell);
    if result.is_ok() {
        state.scene_layer_signature.clear();
        state.inspector_signature.clear();
        state.outliner_document = None;
    }
    result
}

fn update_asset_drag(world: &mut World, state: &mut EditorAppState, input: &UiInputState) {
    let Some(drag) = state.project_drag.clone() else {
        set_node_visible(world, ASSET_DRAG_GHOST, false);
        return;
    };
    if input.primary_released {
        if drag.active {
            let target = detected_drop_target(world, input.pointer);
            perform_asset_drop(world, state, &drag, &target, input.pointer);
        }
        state.project_drag = None;
        set_node_visible(world, ASSET_DRAG_GHOST, false);
        return;
    }
    if !input.primary_down {
        state.project_drag = None;
        set_node_visible(world, ASSET_DRAG_GHOST, false);
        return;
    }
    let dx = input.pointer.x - drag.start.x;
    let dy = input.pointer.y - drag.start.y;
    if drag.active || dx * dx + dy * dy >= 25.0 {
        let mut active = drag;
        active.active = true;
        state.project_drag = Some(active.clone());
        state.project_selected = Some(active.path.clone());
        state.status = format!("Dragging {}", active.path);
        let name = active
            .path
            .rsplit('/')
            .next()
            .unwrap_or(active.path.as_str());
        set_label(
            world,
            ASSET_DRAG_GHOST,
            &format!("{} · {}", name, active.kind.label()),
        );
        set_overlay_layout(
            world,
            ASSET_DRAG_GHOST,
            input.pointer.x + 12.0,
            input.pointer.y + 12.0,
            260.0,
            26.0,
        );
        set_node_visible(world, ASSET_DRAG_GHOST, true);
    }
}

fn rebuild_inspector(world: &mut World, state: &mut EditorAppState) {
    let mode = active_document_mode(world);
    let is_scene = mode.is_some_and(EditorDocumentMode::is_scene);
    let is_scene3d = mode.is_some_and(EditorDocumentMode::is_scene3d);
    let is_ui = mode.is_some_and(EditorDocumentMode::is_ui);
    let (active, selection, properties) = {
        let Some(shell) = world.get_resource::<EditorShell>() else {
            return;
        };
        (shell.active_id(), shell.selection(), shell.properties())
    };
    if state.color_picker.as_ref().is_some_and(|picker| {
        !properties
            .iter()
            .any(|property| property.id == picker.property)
    }) {
        color_picker::close(world, &mut state.color_picker, COLOR_PICKER_PREFIX);
    }
    let signature = format!(
        "{}|{}|{}|{}|{}",
        active.map(|id| id.0).unwrap_or(0),
        is_scene,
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
    state.show_object_settings = is_scene && !properties.is_empty();
    set_node_visible(world, INSPECTOR_BODY, is_ui);
    set_node_visible(world, OUTLINER_ACTIONS, is_scene);
    set_node_visible(world, OUTLINER_IMPORT_BUTTON, is_scene3d);
    set_node_visible(world, "editor_app_open_model_preview", is_scene3d);
    set_node_visible(world, OBJECT_SETTINGS, state.show_object_settings);
    if is_scene {
        let title = if selection.len() > 1 {
            format!(
                "Object Settings · {} selected (editing {})",
                selection.len(),
                selection.primary().unwrap_or("primary")
            )
        } else {
            "Object Settings".to_string()
        };
        set_label(world, OBJECT_SETTINGS_TITLE, &title);
    }
    let list_id = if is_scene {
        OBJECT_SETTINGS_LIST
    } else {
        INSPECTOR_LIST
    };
    let Some(list) = ui_entity(world, list_id) else {
        return;
    };
    clear_children(world, list);
    if properties.is_empty() {
        return;
    }
    let mut group = String::new();
    let mut index = 0;
    while index < properties.len() {
        let property = &properties[index];
        if property.group != group {
            group = property.group.clone();
            let header = chrome::section(
                group.clone(),
                format!("editor_app_inspector_group_{}", chrome::widget_safe(&group)),
            );
            ignit_ui::spawn_subtree(world, &header, list);
        }
        if let Some((prefix, label)) = vector_group_for(&property.id)
            && let Some(end) = vector_group_end(&properties, index, prefix)
        {
            for grouped in &properties[index..end] {
                state
                    .inspector_kinds
                    .insert(grouped.id.clone(), grouped.kind.clone());
            }
            let row = inspector_vector_row(label, &properties[index..end]);
            ignit_ui::spawn_subtree(world, &row, list);
            index = end;
            continue;
        }
        state
            .inspector_kinds
            .insert(property.id.clone(), property.kind.clone());
        let input = inspector_input(property);
        let row = chrome::property_row(
            format!(
                "editor_app_inspector_row_{}",
                chrome::widget_safe(&property.id)
            ),
            property.label.clone(),
            input,
        );
        ignit_ui::spawn_subtree(world, &row, list);
        index += 1;
    }
}

fn vector_group_for(id: &str) -> Option<(&'static str, &'static str)> {
    const GROUPS: [(&str, &str); 10] = [
        ("scene.position.", "Position"),
        ("scene.rotation_euler.", "Rotation"),
        ("scene.scale.", "Scale"),
        ("scene.light.position.", "Position"),
        ("scene.light.direction.", "Direction"),
        ("scene.camera.position.", "Position"),
        ("scene.camera.rotation_euler.", "Rotation"),
        ("scene.audio_source.position.", "Position"),
        ("scene.audio_zone.position.", "Position"),
        ("scene.audio_zone.rotation_euler.", "Rotation"),
    ];
    GROUPS
        .iter()
        .find(|(prefix, _)| id.starts_with(prefix))
        .map(|(prefix, label)| (*prefix, *label))
}

fn vector_group_end(
    properties: &[PropertyDescriptor],
    start: usize,
    prefix: &str,
) -> Option<usize> {
    let axes = ["x", "y", "z"];
    if start + axes.len() > properties.len() {
        return None;
    }
    let group = &properties[start].group;
    for (offset, axis) in axes.iter().enumerate() {
        let property = &properties[start + offset];
        if property.group != *group || property.id != format!("{prefix}{axis}") {
            return None;
        }
    }
    Some(start + axes.len())
}

fn inspector_vector_row(label: &str, properties: &[PropertyDescriptor]) -> UiDocumentNode {
    let first_id = properties
        .first()
        .map(|property| property.id.as_str())
        .unwrap_or("vector");
    let mut fields = UiDocumentNode::new(format!(
        "editor_app_inspector_vector_fields_{}",
        chrome::widget_safe(first_id)
    ))
    .layout(
        UiLayout::row()
            .grow()
            .height(28.0)
            .gap(3.0)
            .align_items(ignit_ui::UiAlign::Center)
            .shrink(1.0),
    );
    for (property, axis) in properties.iter().zip(["X", "Y", "Z"]) {
        let field = inspector_input_with_width(property, 72.0);
        let prefix = property
            .id
            .rsplit_once('.')
            .map(|(prefix, _)| prefix)
            .unwrap_or(property.id.as_str());
        fields = fields
            .child(
                UiDocumentNode::new(format!(
                    "editor_app_inspector_axis_{}_{}",
                    chrome::widget_safe(prefix),
                    axis.to_lowercase()
                ))
                .text(axis)
                .layout(UiLayout::default().width(10.0).shrink(0.0))
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 10.0,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    color: UiColor::token("text_muted"),
                    ..Default::default()
                })),
            )
            .child(fill_width(field));
    }
    UiDocumentNode::new(format!(
        "editor_app_inspector_row_{}",
        chrome::widget_safe(first_id)
    ))
    .layout(
        UiLayout::row()
            .width_full()
            .height(32.0)
            .gap(6.0)
            .align_items(ignit_ui::UiAlign::Center)
            .shrink(0.0),
    )
    .child(
        UiDocumentNode::new(format!(
            "editor_app_inspector_vector_label_{}",
            chrome::widget_safe(first_id)
        ))
        .text(label)
        .layout(UiLayout::default().width(56.0).shrink(0.0))
        .style(UiStyle::default().padding_text(UiTextStyle {
            size: 12.0,
            wrap: ignit_ui::UiTextWrap::NoWrap,
            color: UiColor::token("text_muted"),
            ..Default::default()
        })),
    )
    .child(fields)
}

fn inspector_input(property: &PropertyDescriptor) -> UiDocumentNode {
    inspector_input_with_width(property, 190.0)
}

fn inspector_input_with_width(property: &PropertyDescriptor, width: f32) -> UiDocumentNode {
    let id = format!("{INSPECTOR_PREFIX}{}", property.id);
    match &property.kind {
        PropertyKind::Text => {
            chrome::text_field(id, property.value.text().unwrap_or_default(), false, width)
        }
        PropertyKind::Bool => chrome::checkbox(id, property.value.bool().unwrap_or(false), 24.0),
        PropertyKind::Number { min, max, step } => chrome::number_field(
            id,
            chrome::format_number(property.value.number().unwrap_or(0.0)),
            width,
            (*step as f32).max(0.001),
            min.map(|value| value as f32),
            max.map(|value| value as f32),
        ),
        PropertyKind::Integer { min, max } => chrome::integer_field(
            id,
            chrome::format_number(property.value.number().unwrap_or(0.0)),
            width,
            min.map(|value| value as f32),
            max.map(|value| value as f32),
        ),
        PropertyKind::Color => {
            let color = property.value.color().unwrap_or([1.0, 1.0, 1.0, 1.0]);
            color_picker::field(&id, color, width.min(130.0))
        }
        PropertyKind::Choice { options } => {
            let selected = property
                .value
                .text()
                .and_then(|value| options.iter().position(|option| option == value))
                .unwrap_or(0);
            chrome::dropdown(id, options.clone(), selected, width)
        }
        PropertyKind::Vector2 => chrome::text_field(
            id,
            property
                .value
                .vector2()
                .map(|value| format!("{}, {}", value[0], value[1]))
                .unwrap_or_default(),
            false,
            width,
        ),
    }
}

fn viewport_tab_node(document: &ignit_editor::DocumentInfo, active: bool) -> UiDocumentNode {
    let dirty = if document.dirty { " ●" } else { "" };
    let label = format!("{}{}", document.title, dirty);
    let tab_id = format!("{DOC_TAB_PREFIX}{}", document.id.0);
    let close_id = format!("{DOC_TAB_CLOSE_PREFIX}{}", document.id.0);
    let mut tab_style = UiStyle::default().class("panel").radius(4.0);
    tab_style.background = active.then(|| UiColor::token("surface_alt"));
    let tab_button = UiDocumentNode::new(tab_id.clone())
        .layout(
            UiLayout::row()
                .height(24.0)
                .padding_edges(UiEdges {
                    left: UiLengthPercentage::Length(8.0),
                    right: UiLengthPercentage::Length(8.0),
                    top: UiLengthPercentage::Zero,
                    bottom: UiLengthPercentage::Zero,
                })
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: label.clone(),
        })
        .focusable()
        .style(tab_style)
        .child(
            UiDocumentNode::new(format!("{tab_id}_label"))
                .text(label)
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 12.0,
                    weight: if active { 600 } else { 400 },
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    color: if active {
                        UiColor::token("text")
                    } else {
                        UiColor::token("text_muted")
                    },
                    ..Default::default()
                })),
        );
    let close_button = UiDocumentNode::new(close_id.clone())
        .layout(
            UiLayout::row()
                .size(22.0, 24.0)
                .justify(ignit_ui::UiJustify::Center)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .widget(ignit_ui::UiWidgetSpec::Button {
            label: format!("Close {}", document.title),
        })
        .focusable()
        .style(UiStyle::default().class("panel").radius(4.0))
        .child(
            UiDocumentNode::new(format!("{close_id}_label"))
                .text("×")
                .style(UiStyle::default().padding_text(UiTextStyle {
                    size: 13.0,
                    weight: 600,
                    wrap: ignit_ui::UiTextWrap::NoWrap,
                    ..Default::default()
                })),
        );
    UiDocumentNode::new(format!("editor_app_tab_item_{}", document.id.0))
        .layout(
            UiLayout::row()
                .height(26.0)
                .gap(1.0)
                .align_items(ignit_ui::UiAlign::Center)
                .shrink(0.0),
        )
        .child(tab_button)
        .child(close_button)
}

fn rebuild_viewport_tabs(world: &mut World, state: &mut EditorAppState) {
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
    let Some(tabs_entity) = ui_entity(world, VIEWPORT_TABS) else {
        return;
    };
    if signature != state.viewport_tabs_signature {
        state.viewport_tabs_signature = signature;
        clear_children(world, tabs_entity);
        for document in &documents {
            let node = viewport_tab_node(document, active == Some(document.id));
            ignit_ui::spawn_subtree(world, &node, tabs_entity);
        }
    }
    let Some(viewport) = viewport_rect(world).filter(|_| !documents.is_empty()) else {
        set_node_visible(world, VIEWPORT_TABS, false);
        return;
    };
    set_overlay_layout(
        world,
        VIEWPORT_TABS,
        viewport.x,
        viewport.y,
        viewport.width,
        VIEWPORT_TAB_HEIGHT,
    );
    set_node_visible(world, VIEWPORT_TABS, true);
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
    let mode = active_document_mode(world);
    let tool = if mode.is_some_and(EditorDocumentMode::is_scene3d) {
        format!("tool: {} · ", state.scene_view.tool.label())
    } else {
        String::new()
    };
    let text = format!(
        "{} {} · {}undo: {} · redo: {} · {}",
        title,
        if dirty { "●" } else { "" },
        tool,
        undo,
        redo,
        state.status
    );
    set_label(world, STATUS, &text);
}

fn update_isolate_button(world: &mut World, state: &EditorAppState) {
    let active = state.scene_view.isolated().is_some();
    set_label(
        world,
        "editor_app_preview_isolate_label",
        if active {
            "Show All"
        } else {
            "Isolate Selected"
        },
    );
}

fn update_viewport_overlay(world: &mut World, state: &EditorAppState, visible: bool) {
    if !visible {
        set_node_visible(world, TRANSFORM_TOOLBAR, false);
        set_node_visible(world, ORIENTATION_TOOLBAR, false);
        set_node_visible(world, PHYSICS_TOOLBAR, false);
        set_node_visible(world, TRANSFORM_TOOLTIP, false);
        set_node_visible(world, TRANSFORM_HUD, false);
        set_node_visible(world, OBJECT_SETTINGS, false);
        return;
    }
    let Some(viewport) = world
        .get_resource::<UiViewportRect>()
        .and_then(|viewport| viewport.rect())
    else {
        set_node_visible(world, TRANSFORM_TOOLBAR, false);
        set_node_visible(world, ORIENTATION_TOOLBAR, false);
        set_node_visible(world, PHYSICS_TOOLBAR, false);
        set_node_visible(world, TRANSFORM_TOOLTIP, false);
        set_node_visible(world, TRANSFORM_HUD, false);
        set_node_visible(world, OBJECT_SETTINGS, false);
        return;
    };
    let is_2d = active_document_mode(world) == Some(EditorDocumentMode::Scene2d);
    let orientation_width = if is_2d {
        ORIENTATION_TOOLBAR_2D_WIDTH
    } else {
        ORIENTATION_TOOLBAR_WIDTH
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
            .or_else(|| Some(UiId::from(ROOT)))
    };
    if let Some(parent) = parent.as_ref() {
        reparent_overlay(world, TRANSFORM_TOOLBAR, parent);
        reparent_overlay(world, ORIENTATION_TOOLBAR, parent);
        reparent_overlay(world, PHYSICS_TOOLBAR, parent);
        reparent_overlay(world, TRANSFORM_HUD, parent);
        reparent_overlay(world, TRANSFORM_TOOLTIP, parent);
        reparent_overlay(world, OBJECT_SETTINGS, parent);
    }
    let adjust = |x: f32, y: f32| {
        if floating {
            (x - viewport.x, y - viewport.y)
        } else {
            (x, y)
        }
    };
    let combined_width = TRANSFORM_TOOLBAR_WIDTH
        + TRANSFORM_TOOLBAR_GAP
        + orientation_width
        + TRANSFORM_TOOLBAR_GAP
        + PHYSICS_TOOLBAR_WIDTH;
    let (toolbar_x, toolbar_y) = adjust(
        viewport.x + (viewport.width - combined_width).max(0.0) * 0.5,
        viewport.y + VIEWPORT_TAB_HEIGHT + 8.0,
    );
    set_overlay_layout(
        world,
        TRANSFORM_TOOLBAR,
        toolbar_x,
        toolbar_y,
        TRANSFORM_TOOLBAR_WIDTH,
        36.0,
    );
    let (orientation_x, orientation_y) = adjust(
        viewport.x
            + (viewport.width - combined_width).max(0.0) * 0.5
            + TRANSFORM_TOOLBAR_WIDTH
            + TRANSFORM_TOOLBAR_GAP,
        viewport.y + VIEWPORT_TAB_HEIGHT + 8.0,
    );
    set_overlay_layout(
        world,
        ORIENTATION_TOOLBAR,
        orientation_x,
        orientation_y,
        orientation_width,
        36.0,
    );
    let (physics_x, physics_y) = adjust(
        viewport.x
            + (viewport.width - combined_width).max(0.0) * 0.5
            + TRANSFORM_TOOLBAR_WIDTH
            + TRANSFORM_TOOLBAR_GAP
            + orientation_width
            + TRANSFORM_TOOLBAR_GAP,
        viewport.y + VIEWPORT_TAB_HEIGHT + 8.0,
    );
    set_overlay_layout(
        world,
        PHYSICS_TOOLBAR,
        physics_x,
        physics_y,
        PHYSICS_TOOLBAR_WIDTH,
        36.0,
    );
    set_node_visible(world, TRANSFORM_TOOLBAR, true);
    set_node_visible(world, ORIENTATION_TOOLBAR, true);
    set_node_visible(world, PHYSICS_TOOLBAR, true);
    let active_tool = if is_2d {
        state.scene2d_view.tool
    } else {
        state.scene_view.tool
    };
    let active_orientation = if is_2d {
        state.scene2d_view.orientation
    } else {
        state.scene_view.orientation
    };
    for (id, tool) in [
        ("editor_app_tool_move", SceneTransformTool::Move),
        ("editor_app_tool_rotate", SceneTransformTool::Rotate),
        ("editor_app_tool_scale", SceneTransformTool::Scale),
    ] {
        set_tool_button_active(world, id, active_tool == tool);
    }
    set_node_visible(world, &format!("{ORIENTATION_BUTTON_PREFIX}view"), !is_2d);
    for (id, orientation) in [
        ("editor_app_orientation_world", TransformOrientation::World),
        ("editor_app_orientation_local", TransformOrientation::Local),
        ("editor_app_orientation_view", TransformOrientation::View),
    ] {
        set_tool_button_active(world, id, active_orientation == orientation);
    }
    let physics_playing = if is_2d {
        state.scene2d_physics_playing
    } else {
        state.scene3d_physics_playing
    };
    set_tool_button_active(world, PHYSICS_TOGGLE, physics_playing);

    let hud = if is_2d {
        state.scene2d_view.modal.as_ref().map(|modal| {
            let valid = modal.buffer.is_empty() || modal.buffer.parse::<f32>().is_ok();
            (
                scene2d_modal_text(modal),
                if valid {
                    UiColor::Rgba([1.0, 1.0, 1.0, 1.0])
                } else {
                    UiColor::Rgba([1.0, 0.35, 0.35, 1.0])
                },
            )
        })
    } else {
        state.scene_view.hud().map(|(text, tone)| {
            (
                text.to_string(),
                match tone {
                    ignit_scene_editor::HudTone::Incomplete
                    | ignit_scene_editor::HudTone::Cancelled => {
                        UiColor::Rgba([1.0, 0.35, 0.35, 1.0])
                    }
                    ignit_scene_editor::HudTone::Active => UiColor::Rgba([1.0, 1.0, 1.0, 1.0]),
                    ignit_scene_editor::HudTone::Committed => UiColor::Rgba([0.4, 1.0, 0.5, 1.0]),
                },
            )
        })
    };
    if let Some((text, color)) = hud {
        set_label(world, TRANSFORM_HUD, &text);
        set_hud_text_color(world, color);
        let (hud_x, hud_y) = adjust(
            viewport.x + (viewport.width - 340.0).max(0.0) * 0.5,
            viewport.y + VIEWPORT_TAB_HEIGHT + 50.0,
        );
        set_overlay_layout(world, TRANSFORM_HUD, hud_x, hud_y, 340.0, 30.0);
        set_node_visible(world, TRANSFORM_HUD, true);
    } else {
        set_node_visible(world, TRANSFORM_HUD, false);
    }

    let settings_width = 372.0_f32.min((viewport.width - 20.0).max(160.0));
    let max_settings_height = (viewport.height - 20.0).max(120.0);
    let content_height = ui_entity(world, OBJECT_SETTINGS_LIST)
        .and_then(|entity| {
            world.get_component_store::<UiComputed>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|computed| computed.rect.height)
            })
        })
        .unwrap_or(0.0);
    let header_height = ui_entity(world, "editor_app_object_settings_header")
        .and_then(|entity| {
            world.get_component_store::<UiComputed>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|computed| computed.rect.height)
            })
        })
        .unwrap_or(24.0);
    let desired_height = if content_height > 0.0 {
        16.0 + header_height + 4.0 + content_height + 8.0
    } else {
        (viewport.height * 0.56).clamp(200.0, 480.0)
    };
    let settings_height = desired_height.min(max_settings_height);
    let (settings_x, settings_y) = adjust(
        viewport.x + 10.0,
        viewport.y + (viewport.height - settings_height - 10.0).max(0.0),
    );
    set_overlay_layout(
        world,
        OBJECT_SETTINGS,
        settings_x,
        settings_y,
        settings_width,
        settings_height,
    );
    set_node_visible(world, OBJECT_SETTINGS, state.show_object_settings);
}

fn reparent_overlay(world: &mut World, id: &str, parent: &UiId) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let parent_entity = world
        .get_resource::<UiForest>()
        .and_then(|forest| forest.find(parent));
    let current_parent = world
        .get_component_store::<ignit_ui::UiNode>()
        .and_then(|store| {
            store
                .get_component(handle.entity.index)
                .and_then(|node| node.parent)
        });
    if let Some(parent_entity) = parent_entity
        && current_parent != Some(parent_entity)
    {
        ignit_ui::reparent(world, &handle.id, parent);
    }
}

fn set_overlay_layout(world: &mut World, id: &str, x: f32, y: f32, width: f32, height: f32) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let current = world
        .get_component_store::<UiLayout>()
        .and_then(|store| store.get_component(handle.entity.index).cloned())
        .unwrap_or_else(UiLayout::row);
    let desired = current
        .clone()
        .absolute()
        .inset(UiEdges {
            left: UiDimension::Length(x),
            right: UiDimension::Auto,
            top: UiDimension::Length(y),
            bottom: UiDimension::Auto,
        })
        .size(width, height);
    if current == desired {
        return;
    }
    handle.set_layout(world, desired);
}

fn transform_tooltip_text(id: &str) -> Option<(&'static str, &'static str)> {
    let id = id
        .strip_suffix("_label")
        .or_else(|| id.strip_suffix("_icon"))
        .unwrap_or(id);
    match id {
        "editor_app_tool_move" => Some((
            "editor_app_tool_move",
            "Move (G) — Translate the selected object on the screen plane or along a constrained axis.",
        )),
        "editor_app_tool_rotate" => Some((
            "editor_app_tool_rotate",
            "Rotate (R) — Rotate the selected object around its pivot.",
        )),
        "editor_app_tool_scale" => Some((
            "editor_app_tool_scale",
            "Scale (S) — Scale the selected object uniformly or along an axis.",
        )),
        "editor_app_orientation_world" => Some((
            "editor_app_orientation_world",
            "World orientation (4) — Align gizmo handles with world X/Y/Z.",
        )),
        "editor_app_orientation_local" => Some((
            "editor_app_orientation_local",
            "Local orientation (5) — Align gizmo handles with the selected object's axes.",
        )),
        "editor_app_orientation_view" => Some((
            "editor_app_orientation_view",
            "View orientation (6) — Align gizmo handles with the camera's view axes.",
        )),
        PHYSICS_TOGGLE => Some((
            PHYSICS_TOGGLE,
            "Physics preview — Enable or disable live physics simulation in the viewport without changing the scene document.",
        )),
        _ => None,
    }
}

fn update_transform_tooltip(world: &mut World, state: &mut EditorAppState) {
    let pointer = world
        .get_resource::<UiFrameInput>()
        .map(|input| input.0.pointer)
        .or_else(|| {
            world
                .get_resource::<UiInputState>()
                .map(|input| input.pointer)
        })
        .unwrap_or_default();
    let hovered = ignit_ui::hit_test(world, pointer).and_then(|hit| {
        transform_tooltip_text(hit.id.as_str()).map(|(key, text)| (key, text, hit.rect))
    });
    let Some((key, text, hit_rect)) = hovered else {
        if !state.transform_tooltip.is_empty() {
            state.transform_tooltip.clear();
        }
        set_node_visible(world, TRANSFORM_TOOLTIP, false);
        return;
    };
    if state.transform_tooltip != key {
        state.transform_tooltip = key.to_string();
        set_label(world, TRANSFORM_TOOLTIP, text);
    }
    let tooltip_parent = ui_entity(world, TRANSFORM_TOOLTIP).and_then(|entity| {
        let store = world.get_component_store::<ignit_ui::UiNode>()?;
        store
            .get_component(entity.index)
            .and_then(|node| node.parent)
    });
    let parent_rect = tooltip_parent
        .and_then(|parent| {
            let store = world.get_component_store::<UiComputed>()?;
            store
                .get_component(parent.index)
                .map(|computed| computed.rect)
        })
        .unwrap_or_else(|| UiRect::new(0.0, 0.0, 1440.0, 900.0));
    let view_rect = viewport_rect(world).unwrap_or(parent_rect);
    let width = 300.0;
    let height = 54.0;
    let min_x = view_rect.x + 8.0;
    let max_x = (view_rect.x + view_rect.width - width - 8.0).max(min_x);
    let target_x = (hit_rect.x + hit_rect.width * 0.5 - width * 0.5).clamp(min_x, max_x);
    let min_y = view_rect.y + 8.0;
    let max_y = (view_rect.y + view_rect.height - height - 8.0).max(min_y);
    let target_y = (hit_rect.y + hit_rect.height + 6.0).clamp(min_y, max_y);
    set_overlay_layout(
        world,
        TRANSFORM_TOOLTIP,
        target_x - parent_rect.x,
        target_y - parent_rect.y,
        width,
        height,
    );
    set_node_visible(world, TRANSFORM_TOOLTIP, true);
}

fn set_tool_button_active(world: &mut World, id: &str, active: bool) {
    let Some(entity) = ui_entity(world, id) else {
        return;
    };
    let desired = active.then(|| UiColor::token("accent"));
    let current = world.get_component_store::<UiStyle>().and_then(|store| {
        store
            .get_component(entity.index)
            .and_then(|style| style.background.clone())
    });
    if current == desired {
        return;
    }
    let mut style = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .unwrap_or_default();
    style.background = desired;
    let _ = world.attach_component(&entity, style);
    mark_ui_dirty(world, entity, UiDirty::PAINT);
}

fn set_hud_text_color(world: &mut World, color: UiColor) {
    let Some(entity) = ui_entity(world, TRANSFORM_HUD) else {
        return;
    };
    let current = world
        .get_component_store::<UiStyle>()
        .and_then(|store| {
            store
                .get_component(entity.index)
                .map(|style| style.text.as_ref().map(|text| text.color.clone()))
        })
        .flatten();
    if current.as_ref() == Some(&color) {
        return;
    }
    let mut style = world
        .get_component_store::<UiStyle>()
        .and_then(|store| store.get_component(entity.index).cloned())
        .unwrap_or_default();
    let mut text_style = style.text.clone().unwrap_or_default();
    text_style.size = 15.0;
    text_style.weight = 600;
    text_style.color = color;
    style.text = Some(text_style);
    let _ = world.attach_component(&entity, style);
    mark_ui_dirty(world, entity, UiDirty::TEXT | UiDirty::PAINT);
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
        state.ui_revision = u64::MAX;
        state.scene2d_revision = u64::MAX;
        state.scene_layer_signature.clear();
        if state.debug_docked {
            install_docked_debug_state(world, true);
        }
    } else {
        stop_audio_preview(world, state);
        state.scene_view.exit_free_flight(world);
        if let Some(mut shell) = world.get_resource_mut::<EditorShell>() {
            shell.commit_pending("Hide editor");
            shell.select(Selection::none());
        }
        state.outliner_selection = Selection::none();
        state.outliner_anchor = None;
        state.preview_selected_material = 0;
        state.inspector_signature.clear();
        state.scene_view.set_isolated(None);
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
        } else {
            state.scene_view.hide_transform_gizmo(world);
        }
        hide_marker(world);
        hide_ui_selection_outline(world);
        hide_scene2d_selection_outline(world);
        hide_scene2d_camera_marker(world);
        clear_scene2d_markers(world);
        clear_ui_preview(world, state);
        clear_scene2d_preview(world, state);
        clear_scene2d_overlay_viewport(world);
        hide_scene_layer_2d_outline(world);
        clear_scene_layers(world, state);
        physics_preview::clear_preview_3d(world);
        physics_preview::set_host_paused_3d(world, false);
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
        close_outliner_context_menu(world, state);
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
            ADD_IMPORT_ASSET_DROPDOWN,
            ADD_SHAPE_WINDOW,
            IMPORT_MODEL_WINDOW,
            ADD_IMPORT_SHAPE_KIND,
            ADD_MATERIAL_EDITOR,
            PROJECT_EXPLORER,
            PROJECT_EXPLORER_TREE,
            PROJECT_EXPLORER_TREE_SCROLL,
            PROJECT_EXPLORER_GRID,
            PROJECT_EXPLORER_GRID_SCROLL,
            PROJECT_EXPLORER_SEARCH,
            PROJECT_EXPLORER_PICKER_BAR,
            PROJECT_EXPLORER_REFRESH,
            "editor_app_preview_channel_base_color_browse",
            "editor_app_add_import_channel_base_color_browse",
            ADD_IMPORT_BROWSE_BUTTON,
            OBJECT_SETTINGS,
            OBJECT_SETTINGS_LIST,
            "editor_app_preview_isolate_hint",
            ORIENTATION_TOOLBAR,
            PHYSICS_TOOLBAR,
            PHYSICS_TOGGLE,
            TRANSFORM_TOOLTIP,
            "editor_app_orientation_world",
            "editor_app_orientation_local",
            "editor_app_orientation_view",
        ] {
            assert!(forest.find(&id.into()).is_some(), "missing {id}");
        }
        drop(forest);
        let viewport = *world.get_resource::<UiViewportRect>().unwrap();
        assert!(viewport.valid);
        assert!(viewport.width > 0.0);
        assert!(viewport.height > 0.0);

        let state = EditorAppState::default();
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        let group_rect = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        let tools = group_rect(&world, "editor_app_tool_group");
        let orientation = group_rect(&world, "editor_app_orientation_group");
        assert!(
            orientation.x >= tools.x + tools.width + 4.0,
            "orientation buttons are spaced away from the transform tools: {tools:?} vs {orientation:?}"
        );
        let texts: Vec<String> = world
            .get_component_store::<UiText>()
            .unwrap()
            .components
            .iter()
            .map(|text| text.value.clone())
            .collect();
        for symbol in ["⊕", "❖", "○"] {
            assert!(texts.iter().any(|text| text == symbol), "missing {symbol}");
        }
    }

    #[test]
    fn toolbar_symbol_glyphs_share_vertical_center() {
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
        let mut text = ignit_ui_text::TextEngine::new();
        ignit_ui::update(&mut world, &mut text);
        let state = EditorAppState::default();
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);

        let computed_rect = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        let mut glyph_centers = Vec::new();
        for (id, symbol) in [
            ("editor_app_tool_move", "↔"),
            ("editor_app_tool_rotate", "↻"),
            ("editor_app_tool_scale", "↗"),
            ("editor_app_orientation_world", "⊕"),
            ("editor_app_orientation_local", "❖"),
            ("editor_app_orientation_view", "○"),
        ] {
            let label_id = format!("{id}_label");
            let button = computed_rect(&world, id);
            let label = computed_rect(&world, &label_id);
            let button_center_y = button.y + button.height * 0.5;
            let label_center_y = label.y + label.height * 0.5;
            assert!(
                (label_center_y - button_center_y).abs() <= 0.5,
                "{id} label is not vertically centered in its button: {label:?} vs {button:?}"
            );

            let label_entity = ui_entity(&world, &label_id).unwrap();
            let style = world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(label_entity.index).cloned())
                .and_then(|style| style.text.clone())
                .unwrap_or_else(|| panic!("missing text style for {label_id}"));
            assert!(style.center_glyphs, "{label_id} should center glyph ink");
            let shaped = text.shape(symbol, &style, label.width);
            let glyph = shaped
                .glyphs
                .iter()
                .find(|glyph| glyph.rect[2] > 0.0 && glyph.rect[3] > 0.0)
                .unwrap_or_else(|| panic!("missing glyph for {label_id}"));
            let glyph_center_y = label.y.round() + glyph.rect[1] + glyph.rect[3] * 0.5;
            assert!(
                (glyph_center_y - button_center_y).abs() <= 1.0,
                "{id} glyph center {glyph_center_y} is not aligned with button center {button_center_y}"
            );
            assert!(
                glyph.rect[2] <= button.width && glyph.rect[3] <= button.height,
                "{id} glyph {}x{} clips outside its button {}x{}",
                glyph.rect[2],
                glyph.rect[3],
                button.width,
                button.height
            );
            assert!(
                glyph.rect[0] >= -0.5
                    && glyph.rect[1] >= -0.5
                    && glyph.rect[0] + glyph.rect[2] <= label.width + 0.5
                    && glyph.rect[1] + glyph.rect[3] <= label.height + 0.5,
                "{id} glyph {:?} clips outside its label box {}x{}",
                glyph.rect,
                label.width,
                label.height
            );
            glyph_centers.push((id, glyph_center_y));
        }
        let min = glyph_centers
            .iter()
            .map(|(_, center)| *center)
            .fold(f32::INFINITY, f32::min);
        let max = glyph_centers
            .iter()
            .map(|(_, center)| *center)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max - min <= 0.5,
            "toolbar glyphs do not share a vertical center: {glyph_centers:?}"
        );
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
    fn editor_top_bar_menus_and_scene_actions_live_in_the_right_chrome() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = TOPBAR_HEIGHT;
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let topbar = ui_entity(&world, TOPBAR).expect("global editor top bar");
        let explorer = ui_entity(&world, PROJECT_EXPLORER).expect("project explorer");
        let scene_window = ui_entity(&world, OUTLINER).expect("scene window");
        for id in [MENU_BAR, STATUS] {
            let node = ui_entity(&world, id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(
                ui_ancestor_or_self(&world, topbar, node),
                "{id} must live in the editor top bar"
            );
            assert!(
                !ui_ancestor_or_self(&world, explorer, node),
                "{id} must not live in Project Explorer"
            );
        }
        for id in [GLOBAL_SAVE_BUTTON, GLOBAL_CLOSE_BUTTON] {
            let node = ui_entity(&world, id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(
                ui_ancestor_or_self(&world, scene_window, node),
                "{id} must live in the Scene window"
            );
            assert!(
                !ui_ancestor_or_self(&world, topbar, node),
                "{id} must not live in the editor top bar"
            );
            assert!(
                !ui_ancestor_or_self(&world, explorer, node),
                "{id} must not live in Project Explorer"
            );
        }
        assert!(
            ui_entity(&world, "editor_app_close").is_none(),
            "Exit is only in the File menu, not duplicated in the top bar"
        );

        let rect = |id: &str| {
            let entity = ui_entity(&world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap_or_else(|| panic!("missing computed rect for {id}"))
                .rect
        };
        let topbar_rect = rect(TOPBAR);
        assert!(topbar_rect.x.abs() < 0.5);
        assert!(topbar_rect.y.abs() < 0.5);
        assert!((topbar_rect.width - 1440.0).abs() < 0.5);
        assert!((topbar_rect.height - TOPBAR_HEIGHT).abs() < 0.5);
        let menu_rect = rect(MENU_BAR);
        assert!(
            menu_rect.x < 1440.0 * 0.5,
            "the editor menu bar should sit on the top left: {menu_rect:?}"
        );
        for id in [OUTLINER, PROJECT_EXPLORER] {
            let panel = rect(id);
            assert!(
                panel.y >= topbar_rect.y + topbar_rect.height - 0.5,
                "{id} must stay below the top bar: {panel:?} vs {topbar_rect:?}"
            );
        }

        world.insert_resource(EngineEvents::default());
        let mut state = EditorAppState::default();
        handle_menu_action(&mut world, &mut state, "editor.exit");

        let events = world.get_resource::<EngineEvents>().unwrap();
        assert!(matches!(events.0.as_slice(), [EngineEvent::RequestClose]));
    }

    #[test]
    fn editor_top_bar_menus_open_dropdowns_from_the_left() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = TOPBAR_HEIGHT;
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        if let Some(handle) = UiHandle::find(&world, &UiId::from(TOPBAR)) {
            let _ = world.attach_component(&handle.entity, UiPaintOrder(TOPBAR_PAINT_ORDER));
        }
        world.insert_resource(UiMenuBar::new(MENU_BAR, editor_menus()));
        ignit_ui::menu::update(&mut world);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let button = world
            .get_resource::<UiForest>()
            .unwrap()
            .find(&"__ui_menu_button_3".into())
            .expect("View menu button");
        let button_rect = world
            .get_component_store::<UiComputed>()
            .unwrap()
            .get_component(button.index)
            .unwrap()
            .rect;
        assert!(
            button_rect.x < 720.0,
            "View menu should be in the top-left cluster: {button_rect:?}"
        );
        world
            .get_resource_mut::<ignit_ecs::Events<UiEvent>>()
            .unwrap()
            .send(UiEvent::Click {
                entity: button,
                id: UiId::from("__ui_menu_button_3"),
            });
        ignit_ui::menu::update(&mut world);
        ignit_ui::update(&mut world, &mut text);

        let forest = world.get_resource::<UiForest>().unwrap();
        let popup = forest
            .find(&"__ui_menu_popup_3".into())
            .expect("View dropdown popup");
        assert!(forest.find(&"__ui_menu_item_3_4".into()).is_some());
        let topbar = forest.find(&UiId::from(TOPBAR)).unwrap();
        let computed = world.get_component_store::<UiComputed>().unwrap();
        let popup_z = computed.get_component(popup.index).unwrap().z_index;
        let topbar_z = computed.get_component(topbar.index).unwrap().z_index;
        assert!(
            popup_z > topbar_z,
            "menu popup must paint above the top bar: popup {popup_z} vs top bar {topbar_z}"
        );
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
    fn unified_ui_canvas_draws_selection_outline_and_hides_it() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        world.insert_resource(dock);
        world.insert_resource(UiViewportRect::full(1440.0, 900.0));
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();

        let mut shell = EditorShell::new();
        let _ui = shell.open_document(Box::new(starter_ui()), None);
        shell.select_one("headline");
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let document = active_ui(&world).expect("active UI document");
        sync_ui_preview(&mut world, &mut state, &document, 1);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        sync_center(&mut world, &mut state);

        let outline = ui_entity(&world, UI_SELECTION_OUTLINE).expect("UI selection outline");
        let visible = |world: &World| {
            world.get_component_store::<UiStyle>().and_then(|store| {
                store
                    .get_component(outline.index)
                    .and_then(|style| style.visible)
            })
        };
        assert_eq!(visible(&world), Some(true));
        let layout = world
            .get_component_store::<UiLayout>()
            .and_then(|store| store.get_component(outline.index).cloned())
            .unwrap();
        assert!(matches!(
            layout.width,
            UiDimension::Length(width) if width > 0.0
        ));
        assert!(matches!(
            layout.height,
            UiDimension::Length(height) if height > 0.0
        ));

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::none());
        update_ui_selection_outline(&mut world);
        assert_eq!(visible(&world), Some(false));

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one("headline");
        update_ui_selection_outline(&mut world);
        assert_eq!(visible(&world), Some(true));
        hide_ui_selection_outline(&mut world);
        assert_eq!(visible(&world), Some(false));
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
        // F5 Animation, F6 ECS, F7 Pipeline, F10 Audio.
        let expected = [
            PanelId::Performance,
            PanelId::Console,
            PanelId::Rendering,
            PanelId::Animation,
            PanelId::Ecs,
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
    fn default_layout_keeps_the_scene_panel_and_exposes_the_ecs_debug_panel() {
        let layout = default_layout();
        let regions = layout.regions(UiRect::new(0.0, 0.0, 1440.0, 900.0));
        let outliner = regions
            .leaves
            .iter()
            .find(|leaf| leaf.tabs.iter().any(|window| window.as_str() == OUTLINER))
            .expect("scene panel leaf");
        let explorer = regions
            .leaves
            .iter()
            .find(|leaf| {
                leaf.tabs
                    .iter()
                    .any(|window| window.as_str() == PROJECT_EXPLORER)
            })
            .expect("project explorer leaf");
        let viewport = regions.viewport.expect("viewport");
        assert!(outliner.rect.x + outliner.rect.width <= viewport.x + 0.01);
        assert!(
            explorer.rect.y >= outliner.rect.y + outliner.rect.height - 0.01,
            "Project Explorer sits below the Scene window: {outliner:?} vs {explorer:?}"
        );
        assert!(
            explorer.rect.y >= viewport.y + viewport.height - 0.01,
            "Project Explorer spans the full bottom row: {viewport:?} vs {explorer:?}"
        );
        assert!(
            (explorer.rect.width - 1440.0).abs() < 0.5,
            "the bottom Project Explorer row is full width: {explorer:?}"
        );
        assert!(
            EDITOR_DEBUG_PANELS.contains(&ignit_debug_ui::EDITOR_PANEL_IDS[4]),
            "the ECS debug panel is available alongside the document panels"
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
        let ecs = debug
            .children
            .iter()
            .find(|item| item.label == "ECS")
            .expect("ECS panel entry");
        assert_eq!(ecs.action.as_deref(), Some("view.ecs"));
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
                .any(|item| item.label == "Project Explorer"
                    && item.action.as_deref() == Some("view.project_explorer"))
        );
        assert!(
            view.items
                .iter()
                .any(|item| item.label == "Debug Panels" && !item.children.is_empty())
        );
    }

    #[test]
    fn scene_search_filters_outliner_rows_and_clears() {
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
        let mut doc = starter_scene();
        let model_id = doc.add_model_from_path("Models/Fox.glb").unwrap();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(doc), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        rebuild_outliner(&mut world, &mut state);
        let all = state.outliner_map.len();
        assert!(all >= 3);

        let entity = world.spawn_entity();
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::ValueChanged {
                entity,
                id: SCENE_SEARCH.into(),
                value: "fox".into(),
            }],
        );
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map, vec![model_id]);

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity,
                id: SCENE_SEARCH_CLEAR.into(),
            }],
        );
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.len(), all);
        assert!(state.outliner_filter.is_empty());
    }

    #[test]
    fn scene_outliner_expands_entities_to_show_attached_components() {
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

        let document = starter_scene();
        let scene = document.scene().clone();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(document), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        state.scene_view.sync(&mut world, &scene, 1);

        rebuild_outliner(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let base_len = state.outliner_map.len();
        let cube_index = state
            .outliner_map
            .iter()
            .position(|id| id == "cube")
            .expect("cube row");
        let toggle_id = format!("{OUTLINER_TOGGLE_PREFIX}{cube_index}");
        let arrow_label = |world: &World| {
            ui_entity(world, &format!("{toggle_id}_label")).and_then(|entity| {
                world.get_component_store::<UiText>().and_then(|store| {
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
            })
        };
        assert_eq!(arrow_label(&world).as_deref(), Some("▸"));

        let components = state.scene_view.object_component_names(&world, "cube");
        assert!(components.iter().any(|name| name == "ModelDescriptor"));
        let entity = world.spawn_entity();
        let click = |id: String| UiEvent::Click {
            entity,
            id: id.into(),
        };
        handle_events(&mut world, &mut state, &[click(toggle_id.clone())]);
        rebuild_outliner(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(arrow_label(&world).as_deref(), Some("▾"));
        assert_eq!(state.outliner_map.len(), base_len + components.len());
        assert_eq!(state.outliner_map[cube_index], "cube");
        assert_eq!(state.outliner_map[cube_index + 1], "cube");
        let child_label = ui_entity(
            &world,
            &format!("{OUTLINER_PREFIX}{}_label", cube_index + 1),
        )
        .unwrap();
        assert_eq!(
            world.get_component_store::<UiText>().and_then(|store| store
                .get_component(child_label.index)
                .map(|text| text.value.clone())),
            Some(components[0].clone())
        );

        // Clicking a component row selects its owning scene object.
        handle_events(
            &mut world,
            &mut state,
            &[click(format!("{OUTLINER_PREFIX}{}", cube_index + 1))],
        );
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("cube")
        );
        rebuild_outliner(&mut world, &mut state);

        // Collapsing restores the direct-child tree.
        handle_events(&mut world, &mut state, &[click(toggle_id.clone())]);
        rebuild_outliner(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(arrow_label(&world).as_deref(), Some("▸"));
        assert_eq!(state.outliner_map.len(), base_len);

        // Selecting one entity auto-expands its components, and a manual
        // collapse stays collapsed while the selection is unchanged.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::none());
        state.outliner_selection = Selection::none();
        let cube_index = state
            .outliner_map
            .iter()
            .position(|id| id == "cube")
            .expect("cube row");
        let toggle_id = format!("{OUTLINER_TOGGLE_PREFIX}{cube_index}");
        handle_events(
            &mut world,
            &mut state,
            &[click(format!("{OUTLINER_PREFIX}{cube_index}"))],
        );
        rebuild_outliner(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(arrow_label(&world).as_deref(), Some("▾"));
        assert_eq!(state.outliner_map.len(), base_len + components.len());
        handle_events(&mut world, &mut state, &[click(toggle_id)]);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.len(), base_len);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(
            state.outliner_map.len(),
            base_len,
            "manual collapse must not be undone by subsequent frames"
        );

        // Light rows expose their own attached preview components.
        let light_index = state
            .outliner_map
            .iter()
            .position(|id| id == "key")
            .expect("light row");
        let light_toggle = format!("{OUTLINER_TOGGLE_PREFIX}{light_index}");
        handle_events(&mut world, &mut state, &[click(light_toggle)]);
        rebuild_outliner(&mut world, &mut state);
        assert!(
            state.outliner_map[light_index + 1..]
                .iter()
                .take(1)
                .all(|owner| owner == "key")
        );
        assert!(state.outliner_map.len() > base_len);
    }

    #[test]
    fn outliner_modifier_clicks_select_multiple_and_highlight_each_row() {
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

        let mut document = starter_scene();
        let model_id = document.add_model_from_path("Models/Fox.glb").unwrap();
        let scene = document.scene().clone();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(document), None);
        shell.select(Selection::none());
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        state.scene_view.sync(&mut world, &scene, 1);
        rebuild_outliner(&mut world, &mut state);

        let row_index = |state: &EditorAppState, id: &str| {
            state
                .outliner_map
                .iter()
                .position(|candidate| candidate == id)
                .unwrap_or_else(|| panic!("missing outliner row {id}"))
        };
        let entity = world.spawn_entity();
        let click = |index: usize| UiEvent::Click {
            entity,
            id: format!("{OUTLINER_PREFIX}{index}").into(),
        };
        let shift = UiModifiers {
            shift: true,
            ..Default::default()
        };
        let ctrl = UiModifiers {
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
            let entity = ui_entity(world, &format!("{OUTLINER_PREFIX}{index}")).expect("row");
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
            UiModifiers::default(),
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

        // Ctrl-click toggles floor off again.
        let floor_row = row_index(&state, "floor");
        handle_events_with_modifiers(&mut world, &mut state, &[click(floor_row)], ctrl);
        assert_eq!(
            selection(&world),
            (vec!["cube".to_string()], Some("cube".into()))
        );
        rebuild_outliner(&mut world, &mut state);

        // Plain click resets the anchor; Shift-click selects the range.
        let floor_row = row_index(&state, "floor");
        handle_events_with_modifiers(
            &mut world,
            &mut state,
            &[click(floor_row)],
            UiModifiers::default(),
        );
        rebuild_outliner(&mut world, &mut state);
        let model_row = row_index(&state, &model_id);
        handle_events_with_modifiers(&mut world, &mut state, &[click(model_row)], shift);
        assert_eq!(
            selection(&world),
            (
                vec!["floor".to_string(), "cube".to_string(), model_id.clone()],
                Some(model_id.clone())
            )
        );

        // Normal click replaces multi selection with the single item.
        rebuild_outliner(&mut world, &mut state);
        let cube_row = row_index(&state, "cube");
        handle_events_with_modifiers(
            &mut world,
            &mut state,
            &[click(cube_row)],
            UiModifiers::default(),
        );
        assert_eq!(
            selection(&world),
            (vec!["cube".to_string()], Some("cube".into()))
        );
    }

    #[test]
    fn multi_selection_object_settings_edits_duplicate_and_delete() {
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

        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::multiple(["floor", "cube"]));
        state.inspector_signature.clear();
        rebuild_inspector(&mut world, &mut state);
        let title = ui_entity(&world, OBJECT_SETTINGS_TITLE).and_then(|entity| {
            world.get_component_store::<UiText>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .map(|text| text.value.clone())
            })
        });
        assert_eq!(
            title.as_deref(),
            Some("Object Settings · 2 selected (editing cube)")
        );

        handle_menu_action(&mut world, &mut state, "editor.duplicate");
        let (entity_count, selected_count) = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            (document.scene().entities.len(), shell.selection().len())
        };
        assert_eq!(entity_count, 4);
        assert_eq!(selected_count, 2);

        handle_toolbar(&mut world, &mut state, "editor_app_delete");
        let (entity_count, selection_empty) = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            (
                document.scene().entities.len(),
                shell.selection().is_empty(),
            )
        };
        assert_eq!(entity_count, 2);
        assert!(selection_empty);

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::multiple(["floor", "cube"]));
        state.inspector_signature.clear();
        rebuild_inspector(&mut world, &mut state);
        let entity = world.spawn_entity();
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Submit {
                entity,
                id: format!("{INSPECTOR_PREFIX}scene.position.x").into(),
                value: "4.0".into(),
            }],
        );
        {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            assert_eq!(document.scene().entities[0].transform.position[0], 4.0);
            assert_eq!(document.scene().entities[1].transform.position[0], 4.0);
        }
        handle_toolbar(&mut world, &mut state, "editor_app_delete");
        {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            assert!(document.scene().entities.is_empty());
            assert!(shell.selection().is_empty());
        }
        state.inspector_signature.clear();
        rebuild_inspector(&mut world, &mut state);
        let visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| {
                ui_entity(&world, OBJECT_SETTINGS)
                    .and_then(|entity| store.get_component(entity.index).map(|style| style.visible))
            })
            .flatten();
        assert_eq!(visible, Some(false));
    }

    #[test]
    fn hiding_editor_clears_whole_multi_selection() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.select(Selection::multiple(["floor", "cube"]));
        world.insert_resource(shell);
        let mut state = EditorAppState {
            outliner_anchor: Some("cube".into()),
            inspector_signature: "cached".into(),
            ..Default::default()
        };

        set_editor_visible(&mut world, &mut state, false);

        let shell = world.get_resource::<EditorShell>().unwrap();
        assert!(shell.selection().is_empty());
        assert!(state.outliner_selection.is_empty());
        assert_eq!(state.outliner_anchor, None);
        assert!(state.inspector_signature.is_empty());
    }

    #[test]
    fn scene_outliner_scroll_reaches_trailing_rows() {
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
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "gray",
            SceneMaterial::Color {
                albedo: [0.5, 0.5, 0.5, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        for index in 0..80 {
            scene.add_entity(ignit_procgeo::scene::EntityDescriptor {
                physics: None,
                id: Some(format!("entity_{index}")),
                label: Some(format!("Entity {index}")),
                shape: SceneShape::Box {
                    size: [1.0, 1.0, 1.0],
                },
                material: "gray".into(),
                transform: TransformDef::default(),
                material_override: None,
            });
        }
        let mut doc = SceneEditorDocument::new(scene);
        let model_id = doc.add_model_from_path("Models/DamagedHelmet.glb").unwrap();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(doc), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        close_orphaned_windows(&mut world, false);
        ignit_ui::update(&mut world, &mut text);
        rebuild_outliner(&mut world, &mut state);
        assert_eq!(state.outliner_map.last(), Some(&model_id));
        ignit_ui::update(&mut world, &mut text);
        ignit_ui::update(&mut world, &mut text);
        let scroll_entity = ui_entity(&world, OUTLINER_OUTER_SCROLL).unwrap();
        let computed = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(scroll_entity.index).copied())
            .unwrap();
        let scroll = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| store.get_component(scroll_entity.index).copied())
            .unwrap();
        assert!(
            scroll.content_size.height > scroll.viewport_size.height,
            "outliner content should overflow its scroll viewport"
        );
        let pointer = UiPoint::new(
            computed.rect.x + computed.rect.width * 0.5,
            computed.rect.y + 30.0,
        );
        world.insert_resource(UiInputState {
            pointer,
            wheel: UiPoint::new(0.0, 160.0),
            ..Default::default()
        });
        ignit_ui::update(&mut world, &mut text);
        ignit_ui::update(&mut world, &mut text);
        let scroll = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| store.get_component(scroll_entity.index).copied())
            .unwrap();
        assert!(
            scroll.offset.y > 0.0,
            "wheel scrolling over the Scene list should advance it"
        );
    }

    #[test]
    fn object_settings_panel_replaces_scene_inspector_and_groups_transforms() {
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
        let mut doc = starter_scene();
        doc.set_selection(ignit_editor::Selection::single("cube"));
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(doc), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        rebuild_inspector(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let visible = |world: &World, id: &str| {
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| {
                    store
                        .get_component(ui_entity(world, id).unwrap().index)
                        .cloned()
                })
                .and_then(|style| style.visible)
        };
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(true));
        assert_eq!(visible(&world, INSPECTOR_BODY), Some(false));
        for (id, label) in [
            ("editor_app_inspector_row_scene_position_x", "Position"),
            (
                "editor_app_inspector_row_scene_rotation_euler_x",
                "Rotation",
            ),
            ("editor_app_inspector_row_scene_scale_x", "Scale"),
        ] {
            let row = ui_entity(&world, id).unwrap_or_else(|| panic!("missing {id}"));
            let computed = world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(row.index).copied())
                .unwrap();
            assert!(computed.visible, "{id} is visible");
            assert!(
                world
                    .get_component_store::<UiText>()
                    .unwrap()
                    .components
                    .iter()
                    .any(|text| text.value == label),
                "missing grouped label {label}"
            );
        }
        for id in [
            "editor_app_inspector_scene.position.x",
            "editor_app_inspector_scene.rotation_euler.y",
            "editor_app_inspector_scene.scale.z",
            "editor_app_inspector_axis_scene_position_x",
            "editor_app_inspector_axis_scene_rotation_euler_y",
            "editor_app_inspector_axis_scene_scale_z",
        ] {
            assert!(ui_entity(&world, id).is_some(), "missing {id}");
        }
        assert!(
            ui_entity(&world, "editor_app_inspector_scene.rotation.x").is_none(),
            "raw quaternion fields are not shown"
        );
    }

    #[test]
    fn project_explorer_browses_folders_filters_and_selects_assets() {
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
        let computed = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        let explorer_window = computed(&world, PROJECT_EXPLORER);
        let search = computed(&world, PROJECT_EXPLORER_SEARCH);
        assert!(
            search.y >= explorer_window.y + ignit_ui::FLOATING_WINDOW_TITLE_HEIGHT - 0.5,
            "Project Explorer search clears the title bar: {explorer_window:?} vs {search:?}"
        );
        let mut state = EditorAppState {
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![
                "Models/Robots/Drone.glb".to_string(),
                "Models/Crate.glb".to_string(),
                "Art/Textures/plate.png".to_string(),
                "Scenes/demo.ron".to_string(),
                "Sources/Raw/Crate.blend".to_string(),
            ])),
            preview_assets_loaded: true,
            ..Default::default()
        };
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let art_card = computed(&world, &format!("{PROJECT_EXPLORER_CARD_PREFIX}0"));
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(
                    art_card.x + art_card.width * 0.5,
                    art_card.y + art_card.height * 0.5,
                ),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        assert!(
            state.project_context_menu.is_none(),
            "immutable catalogs do not open the asset context menu"
        );
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_NEW_FOLDER).is_none());
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_NEW_FOLDER);
        assert!(state.project_rename.is_none());
        assert!(state.status.contains("read-only"));
        assert_eq!(
            state
                .project_folders
                .iter()
                .map(|folder| folder.path.as_str())
                .collect::<Vec<_>>(),
            vec![
                "",
                "Art",
                "Art/Textures",
                "Models",
                "Models/Robots",
                "Scenes"
            ]
        );
        assert_eq!(
            state
                .project_grid
                .iter()
                .map(ProjectExplorerItem::path)
                .collect::<Vec<_>>(),
            vec!["Art", "Models", "Scenes"],
            "the Assets folder shows only its direct children (folders here)"
        );
        assert!(
            state
                .project_grid
                .iter()
                .all(ProjectExplorerItem::is_folder)
        );
        for index in 0..state.project_folders.len() {
            let id = format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{index}");
            assert!(ui_entity(&world, &id).is_some(), "missing folder {id}");
        }
        for index in 0..state.project_grid.len() {
            let id = format!("{PROJECT_EXPLORER_CARD_PREFIX}{index}");
            assert!(ui_entity(&world, &id).is_some(), "missing card {id}");
        }

        // Nested folder rows are visibly indented, and the root arrow toggles
        // collapse/expand without navigating away.
        let art_index = state
            .project_folders
            .iter()
            .position(|folder| folder.path == "Art")
            .unwrap();
        let textures_index = state
            .project_folders
            .iter()
            .position(|folder| folder.path == "Art/Textures")
            .unwrap();
        assert!(
            computed(
                &world,
                &format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{textures_index}_label")
            )
            .x > computed(
                &world,
                &format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{art_index}_label")
            )
            .x,
            "child folders are indented below their parent"
        );
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX}0"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert!(
            state.project_collapsed.contains(""),
            "clicking the Assets arrow collapses the tree"
        );
        for index in 1..state.project_folders.len() {
            let id = format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{index}");
            assert!(
                ui_entity(&world, &id).is_none(),
                "collapsed root hides child folder {id}"
            );
        }
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_FOLDER_TOGGLE_PREFIX}0"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert!(state.project_collapsed.is_empty());

        // Clicking the Models folder tree row shows only its direct children.
        let models_index = state
            .project_folders
            .iter()
            .position(|folder| folder.path == "Models")
            .unwrap();
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{models_index}"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(state.project_folder, "Models");
        let crumbs = computed(&world, PROJECT_EXPLORER_BREADCRUMBS);
        let grid_scroll = computed(&world, PROJECT_EXPLORER_GRID_SCROLL);
        assert!(
            (crumbs.x - grid_scroll.x).abs() < 1.0,
            "breadcrumbs start past the folder tree column: {crumbs:?} vs {grid_scroll:?}"
        );
        let separator = ui_entity(
            &world,
            &format!("{PROJECT_EXPLORER_CRUMB_PREFIX}separator_0_label"),
        )
        .expect("breadcrumb separator label");
        assert!(
            world
                .get_component_store::<UiText>()
                .and_then(|store| store
                    .get_component(separator.index)
                    .map(|text| text.value.clone()))
                .is_some_and(|value| value == "›"),
            "breadcrumbs use a chevron separator instead of a slash"
        );
        assert_eq!(
            state
                .project_grid
                .iter()
                .map(ProjectExplorerItem::path)
                .collect::<Vec<_>>(),
            vec!["Models/Robots", "Models/Crate.glb"]
        );
        let crate_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == "Models/Crate.glb")
            .unwrap();
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{crate_index}"),
        );
        assert_eq!(state.project_selected.as_deref(), Some("Models/Crate.glb"));

        // Breadcrumb buttons in the single toolbar navigate back to Assets.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CRUMB_PREFIX}0"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        assert!(state.project_folder.is_empty());
        assert_eq!(state.project_grid.len(), 3);

        // Search runs across every folder regardless of current directory.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{models_index}"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        let entity = world.spawn_entity();
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::ValueChanged {
                entity,
                id: PROJECT_EXPLORER_SEARCH.into(),
                value: "plate".into(),
            }],
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(
            state
                .project_grid
                .iter()
                .map(ProjectExplorerItem::path)
                .collect::<Vec<_>>(),
            vec!["Art/Textures/plate.png"]
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_SEARCH_CLEAR);
        rebuild_project_explorer(&mut world, &mut state);
        assert!(state.project_filter.is_empty());
        assert_eq!(state.project_grid.len(), 2);

        // Selecting Art/Textures shows its direct file with a live texture preview.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_FOLDER_PREFIX}{textures_index}"),
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(state.project_folder, "Art/Textures");
        let preview =
            ui_entity(&world, &format!("{PROJECT_EXPLORER_CARD_PREFIX}0_preview")).unwrap();
        let card_texture = world.get_component_store::<UiImage>().and_then(|store| {
            store
                .get_component(preview.index)
                .map(|image| image.texture.clone())
        });
        assert_eq!(
            card_texture.as_deref(),
            Some("asset:Art/Textures/plate.png"),
            "texture cards render an image preview"
        );
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}0"),
        );
        assert_eq!(
            state.project_selected.as_deref(),
            Some("Art/Textures/plate.png")
        );
        assert!(state.status.contains("Texture"));
    }

    #[test]
    fn project_explorer_context_menu_creates_cut_pastes_renames_and_deletes_folders() {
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
        let computed = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let rel = format!("ignit_editor_ops_{}_{}", std::process::id(), stamp);
        let disk_root = Path::new("Assets").join(&rel);
        std::fs::create_dir_all(&disk_root).expect("create temp asset root");
        let manager = ignit_file_manager::FileManager::global().expect("global manager");
        let mut state = EditorAppState {
            project_assets: Arc::new(ProjectAssetIndex::scan(manager)),
            project_folder: rel.clone(),
            preview_assets_loaded: true,
            ..Default::default()
        };
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        // Right-clicking empty grid space opens the mutation menu for the
        // current folder.
        let grid = computed(&world, PROJECT_EXPLORER_GRID_SCROLL);
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(grid.x + grid.width - 12.0, grid.y + grid.height - 12.0),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        let menu = state.project_context_menu.clone().expect("context menu");
        assert_eq!(menu.folder, rel);
        assert!(menu.target.is_none());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_NEW_FOLDER).is_some());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_RENAME).is_none());
        ignit_ui::update(&mut world, &mut text);
        let new_folder_label = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CONTEXT_NEW_FOLDER}_label"),
        );
        assert!(
            new_folder_label.width > 20.0 && new_folder_label.height > 0.0,
            "context menu item labels must have visible layout space: {new_folder_label:?}"
        );
        let labels: Vec<String> = world
            .get_resource::<ignit_ui::UiDrawList>()
            .unwrap()
            .commands
            .iter()
            .filter_map(|command| match command {
                ignit_ui::UiDrawCommand::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(
            labels.iter().any(|label| label == "New Folder"),
            "context menu must paint its labels: {labels:?}"
        );
        let new_folder_style = world
            .get_resource::<ignit_ui::UiDrawList>()
            .unwrap()
            .commands
            .iter()
            .find_map(|command| match command {
                ignit_ui::UiDrawCommand::Text { text, style, .. } if text == "New Folder" => {
                    Some(style.clone())
                }
                _ => None,
            })
            .expect("New Folder label command");
        assert_eq!(
            new_folder_style.align,
            ignit_ui::UiTextAlign::Start,
            "context menu item text is left-aligned"
        );
        assert!(
            new_folder_style.color[3] > 0.5,
            "context menu labels must have visible text colour"
        );
        let menu_rect = computed(&world, PROJECT_EXPLORER_CONTEXT_MENU);
        assert!(
            menu_rect.width <= 130.0,
            "context menu width should fit its longest label: {menu_rect:?}"
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_NEW_FOLDER);
        assert!(state.project_context_menu.is_none());
        let dialog = ui_entity(&world, PROJECT_EXPLORER_RENAME_DIALOG).unwrap();
        let dialog_visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(dialog.index).cloned())
            .and_then(|style| style.visible);
        assert_eq!(dialog_visible, Some(true));
        let dialog_modal = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| store.get_component(dialog.index).cloned())
            .is_some_and(|widget| {
                matches!(widget.spec, ignit_ui::UiWidgetSpec::Modal { open: true })
            });
        assert!(dialog_modal, "New Folder must open as a modal dialog");
        set_text_field_value(&mut world, PROJECT_EXPLORER_RENAME_INPUT, "");
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_RENAME_CONFIRM);
        assert!(state.project_rename.is_some());
        assert!(state.status.contains("invalid"));
        set_text_field_value(&mut world, PROJECT_EXPLORER_RENAME_INPUT, "Props");
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_RENAME_CONFIRM);
        let dialog_visible = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(dialog.index).cloned())
            .and_then(|style| style.visible);
        assert_eq!(
            dialog_visible,
            Some(false),
            "the folder dialog closes after creation"
        );
        let props = format!("{rel}/Props");
        assert!(manager.asset_exists(&props));
        assert_eq!(state.project_selected.as_deref(), Some(props.as_str()));
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        // Create a sibling folder through the current-folder context menu.
        let grid = computed(&world, PROJECT_EXPLORER_GRID_SCROLL);
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(grid.x + grid.width - 12.0, grid.y + grid.height - 12.0),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_NEW_FOLDER);
        set_text_field_value(&mut world, PROJECT_EXPLORER_RENAME_INPUT, "Art");
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_RENAME_CONFIRM);
        let art = format!("{rel}/Art");
        assert!(manager.asset_exists(&art));
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        // Copy Props into Art through the context menu and paste it.
        let props_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == props)
            .expect("Props card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{props_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        let menu = state
            .project_context_menu
            .clone()
            .expect("item context menu");
        assert_eq!(menu.target.as_deref(), Some(props.as_str()));
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_RENAME).is_some());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_DELETE).is_some());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_CUT).is_some());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_COPY).is_some());
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_COPY);
        let clipboard = state.project_clipboard.clone().expect("copy clipboard");
        assert_eq!(clipboard.path, props);
        assert_eq!(clipboard.mode, ProjectClipboardMode::Copy);

        let art_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == art)
            .expect("Art card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{art_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_COPY).is_some());
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_PASTE).is_some());
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_PASTE);
        let copied = format!("{rel}/Art/Props");
        assert!(manager.asset_exists(&copied));
        assert!(manager.asset_exists(&props));
        assert_eq!(state.project_selected.as_deref(), Some(copied.as_str()));
        assert_eq!(
            state
                .project_clipboard
                .as_ref()
                .map(|clipboard| clipboard.mode),
            Some(ProjectClipboardMode::Copy),
            "copy stays on the clipboard for repeated pastes"
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        // Delete the copied folder, then cut the original Props into Art.
        let copied_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == copied)
            .expect("copied card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{copied_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_DELETE);
        assert!(!manager.asset_exists(&copied));
        assert!(manager.asset_exists(&props));
        navigate_project_folder(&mut world, &mut state, &rel);
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        let props_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == props)
            .expect("Props card after copy");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{props_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_CUT);
        assert_eq!(
            state
                .project_clipboard
                .as_ref()
                .map(|clipboard| clipboard.mode),
            Some(ProjectClipboardMode::Cut)
        );

        let art_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == art)
            .expect("Art card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{art_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        assert!(ui_entity(&world, PROJECT_EXPLORER_CONTEXT_PASTE).is_some());
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_PASTE);
        let moved = format!("{rel}/Art/Props");
        assert!(manager.asset_exists(&moved));
        assert!(!manager.asset_exists(&props));
        assert_eq!(state.project_selected.as_deref(), Some(moved.as_str()));
        assert!(state.project_clipboard.is_none());
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        // Rename and delete the moved folder through its card context menu.
        let moved_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == moved)
            .expect("moved card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{moved_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_RENAME);
        set_text_field_value(&mut world, PROJECT_EXPLORER_RENAME_INPUT, "Actors");
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_RENAME_CONFIRM);
        let renamed = format!("{rel}/Art/Actors");
        assert!(manager.asset_exists(&renamed));
        assert!(!manager.asset_exists(&moved));
        assert_eq!(state.project_selected.as_deref(), Some(renamed.as_str()));
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        let renamed_index = state
            .project_grid
            .iter()
            .position(|item| item.path() == renamed)
            .expect("renamed card");
        let card = computed(
            &world,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{renamed_index}"),
        );
        update_project_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(card.x + card.width * 0.5, card.y + card.height * 0.5),
                secondary_pressed: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, PROJECT_EXPLORER_CONTEXT_DELETE);
        assert!(!manager.asset_exists(&renamed));
        assert!(manager.asset_exists(&art));
        assert!(state.project_selected.is_none());

        let _ = std::fs::remove_dir_all(&disk_root);
        let _ = std::fs::remove_dir(Path::new("Assets"));
    }

    #[test]
    fn project_animation_frame_count_scales_with_clip_duration() {
        assert_eq!(project_animation_frame_count(0.708_333_3), 17);
        assert_eq!(project_animation_frame_count(1.158_333_3), 28);
        assert_eq!(project_animation_frame_count(3.416_666_7), 82);
        assert_eq!(
            project_animation_frame_count(0.0),
            PROJECT_ANIMATION_MIN_FRAMES
        );
        assert_eq!(
            project_animation_frame_count(60.0),
            PROJECT_ANIMATION_MAX_FRAMES
        );
    }

    #[test]
    fn project_explorer_hovering_animated_model_cycles_frames_and_restores_still() {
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
        let preview = |color: u8| EmbeddedTexturePreview {
            width: 1,
            height: 1,
            pixels: vec![color, color, color, 255],
        };
        let path = "Models/Fox.glb".to_string();
        let still = preview(64);
        let frames = vec![preview(80), preview(160)];
        let mut state = EditorAppState {
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![path.clone()])),
            project_folder: "Models".to_string(),
            preview_assets_loaded: true,
            ..Default::default()
        };
        state.project_thumbnails.insert(
            path.clone(),
            ProjectThumbnail {
                stamp: "scan".to_string(),
                preview: Some(still),
                animation_duration: Some(1.0),
            },
        );
        state.project_animations.insert(
            path.clone(),
            ProjectAnimationCache {
                stamp: "scan".to_string(),
                animation: Some(ModelThumbnailAnimation {
                    frames,
                    duration: 1.0,
                }),
            },
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let card = ui_entity(&world, &format!("{PROJECT_EXPLORER_CARD_PREFIX}0")).unwrap();
        let card_rect = world
            .get_component_store::<UiComputed>()
            .and_then(|store| {
                store
                    .get_component(card.index)
                    .map(|computed| computed.rect)
            })
            .unwrap();
        let preview_entity =
            ui_entity(&world, &format!("{PROJECT_EXPLORER_CARD_PREFIX}0_preview")).unwrap();
        let texture = |world: &World| {
            world
                .get_component_store::<UiImage>()
                .and_then(|store| {
                    store
                        .get_component(preview_entity.index)
                        .map(|image| image.texture.clone())
                })
                .unwrap_or_default()
        };
        let still_key = format!("embed:explorer:{path}:scan");
        assert_eq!(texture(&world), still_key);
        let pixel = |world: &World| {
            world
                .get_resource::<UiEmbeddedTextures>()
                .and_then(|textures| textures.0.get(&still_key).map(|texture| texture.pixels[0]))
                .unwrap_or(0)
        };
        assert_eq!(pixel(&world), 64);

        let hover_pointer = UiPoint::new(
            card_rect.x + card_rect.width * 0.5,
            card_rect.y + card_rect.height * 0.5,
        );
        update_project_thumbnail_hover(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: hover_pointer,
                ..Default::default()
            },
        );
        assert_eq!(texture(&world), still_key);
        assert_eq!(pixel(&world), 80);

        state.project_hover_started = Some(Instant::now() - Duration::from_millis(600));
        update_project_thumbnail_hover(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: hover_pointer,
                ..Default::default()
            },
        );
        assert_eq!(pixel(&world), 160);

        update_project_thumbnail_hover(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: UiPoint::new(2.0, 2.0),
                ..Default::default()
            },
        );
        assert_eq!(pixel(&world), 64);
        assert_eq!(texture(&world), still_key);
        assert!(state.project_hovered_model.is_none());
    }

    #[test]
    fn project_explorer_pick_assigns_material_texture_and_model_selection() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.select_one("cube");
        world.insert_resource(shell);
        let entity = selected_proc_entity(&world).expect("selected cube");
        let data = inspect_proc_entity_preview(&entity);
        let mut state = EditorAppState {
            preview_data: Some(data),
            preview_selected_material: 0,
            preview_import_assets: vec!["Models/A.glb".to_string(), "Art/Models/B.glb".to_string()],
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![
                "Art/Textures/plate.png".to_string(),
                "Art/Models/A.glb".to_string(),
                "Art/Models/B.glb".to_string(),
            ])),
            preview_assets_loaded: true,
            ..Default::default()
        };

        sync_preview_lists_from_index(&mut state);
        assert_eq!(
            state.preview_import_assets,
            vec!["Art/Models/A.glb", "Art/Models/B.glb"]
        );
        assert_eq!(state.preview_texture_assets, vec!["Art/Textures/plate.png"]);

        // Texture channel Browse opens a picker; choosing a texture assigns
        // the channel override on the selected entity.
        assert_eq!(
            parse_channel_browse_id("editor_app_preview_channel_base_color_browse"),
            Some((PREVIEW_CHANNEL_PREFIX, "base_color".to_string()))
        );
        assert_eq!(
            parse_channel_browse_id("editor_app_add_import_channel_normal_browse"),
            Some((ADD_CHANNEL_PREFIX, "normal".to_string()))
        );
        assert_eq!(
            channel_target_from_ui_id("editor_app_preview_channel_base_color_row"),
            Some((PREVIEW_CHANNEL_PREFIX, "base_color".to_string()))
        );
        assert_eq!(
            channel_target_from_ui_id("editor_app_add_import_channel_normal_texture"),
            Some((ADD_CHANNEL_PREFIX, "normal".to_string()))
        );
        assert_eq!(
            channel_target_from_ui_id("editor_app_preview_channel_zoom"),
            None
        );
        start_texture_picker(&mut world, &mut state, PREVIEW_CHANNEL_PREFIX, "roughness");
        let picker = state.project_picker.clone().expect("texture picker");
        handle_explorer_pick(&mut world, &mut state, &picker, "Art/Textures/plate.png");
        assert!(state.project_picker.is_none());
        let roughness = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            document
                .scene()
                .entities
                .iter()
                .find(|entity| entity.id.as_deref() == Some("cube"))
                .and_then(|entity| entity.material_override.as_ref())
                .and_then(|material| material.roughness.clone())
                .expect("roughness override")
        };
        assert_eq!(roughness.mode, PbrChannelMode::Texture);
        assert_eq!(roughness.texture.as_deref(), Some("Art/Textures/plate.png"));

        // The add-material editor stores the same assignment without touching
        // the document.
        assign_texture_to_channel(
            &mut world,
            &mut state,
            ADD_CHANNEL_PREFIX,
            "base_color",
            "Art/Textures/plate.png",
        )
        .unwrap();
        let base = state
            .add_material
            .base_color
            .as_ref()
            .expect("new material base colour");
        assert_eq!(base.mode, PbrChannelMode::Texture);
        assert_eq!(base.texture.as_deref(), Some("Art/Textures/plate.png"));
        assert!(
            assign_texture_to_channel(
                &mut world,
                &mut state,
                ADD_CHANNEL_PREFIX,
                "alpha",
                "Art/Textures/plate.png",
            )
            .is_err()
        );

        // Model picker selects the dropdown entry in the import dialog.
        start_model_picker(&mut world, &mut state);
        let picker = state.project_picker.clone().expect("model picker");
        handle_explorer_pick(&mut world, &mut state, &picker, "Art/Models/B.glb");
        assert!(state.project_picker.is_none());
        assert_eq!(state.preview_import_index, 1);
        assert_eq!(state.status, "Selected Art/Models/B.glb");
    }

    #[test]
    fn project_explorer_drag_row_to_viewport_assigns_base_color() {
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
        close_orphaned_windows(&mut world, false);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.select_one("cube");
        world.insert_resource(shell);
        let entity = selected_proc_entity(&world).expect("selected cube");
        let data = inspect_proc_entity_preview(&entity);
        let mut state = EditorAppState {
            preview_data: Some(data),
            preview_selected_material: 0,
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![
                "Art/Textures/plate.png".to_string(),
            ])),
            project_folder: "Art/Textures".to_string(),
            preview_assets_loaded: true,
            ..Default::default()
        };
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        let row =
            ui_entity(&world, &format!("{PROJECT_EXPLORER_CARD_PREFIX}0")).expect("texture card");
        let row_rect = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(row.index).copied())
            .unwrap()
            .rect;
        let row_pointer = UiPoint::new(
            row_rect.x + row_rect.width * 0.5,
            row_rect.y + row_rect.height * 0.5,
        );
        world.insert_resource(UiInputState {
            pointer: row_pointer,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        });
        ignit_ui::update(&mut world, &mut text);
        let events: Vec<UiEvent> = world
            .get_resource::<ignit_ecs::Events<UiEvent>>()
            .map(|events| events.read().cloned().collect())
            .unwrap_or_default();
        handle_explorer_press(
            &mut state,
            &events,
            &UiInputState {
                pointer: row_pointer,
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
        );
        assert_eq!(
            state.project_drag.as_ref().map(|drag| drag.path.as_str()),
            Some("Art/Textures/plate.png")
        );
        state.project_selected = Some("Art/Textures/other.png".to_string());

        let viewport = viewport_rect(&world).expect("viewport");
        let drop_pointer = UiPoint::new(
            viewport.x + viewport.width * 0.5,
            viewport.y + viewport.height * 0.5,
        );
        update_asset_drag(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: drop_pointer,
                primary_down: true,
                ..Default::default()
            },
        );
        assert!(state.project_drag.as_ref().is_some_and(|drag| drag.active));
        assert_eq!(
            state.project_selected.as_deref(),
            Some("Art/Textures/plate.png"),
            "starting a drag moves the visual selection to the dragged asset"
        );
        let ghost = ui_entity(&world, ASSET_DRAG_GHOST).unwrap();
        assert_eq!(
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(ghost.index).cloned())
                .and_then(|style| style.visible),
            Some(true)
        );

        update_asset_drag(
            &mut world,
            &mut state,
            &UiInputState {
                pointer: drop_pointer,
                primary_released: true,
                ..Default::default()
            },
        );
        assert!(state.project_drag.is_none());
        assert!(state.status.contains("Assigned"));
        assert_eq!(
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(ghost.index).cloned())
                .and_then(|style| style.visible),
            Some(false)
        );
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        let base_color = document
            .scene()
            .entities
            .iter()
            .find(|entity| entity.id.as_deref() == Some("cube"))
            .and_then(|entity| entity.material_override.as_ref())
            .and_then(|material| material.base_color.clone())
            .expect("base colour override");
        assert_eq!(base_color.mode, PbrChannelMode::Texture);
        assert_eq!(
            base_color.texture.as_deref(),
            Some("Art/Textures/plate.png")
        );
    }

    #[test]
    fn project_explorer_drop_validates_and_assigns_preview_texture() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.select_one("cube");
        world.insert_resource(shell);
        let entity = selected_proc_entity(&world).expect("selected cube");
        let data = inspect_proc_entity_preview(&entity);
        let mut state = EditorAppState {
            preview_data: Some(data),
            preview_selected_material: 0,
            ..Default::default()
        };

        // Dropping a texture on the model/material preview assigns base colour.
        let texture_drag = AssetDrag {
            path: "Art/Textures/plate.png".to_string(),
            kind: AssetKind::Texture,
            start: UiPoint::ZERO,
            active: true,
        };
        perform_asset_drop(
            &mut world,
            &mut state,
            &texture_drag,
            &DetectedDropTarget {
                kind: DropTargetKind::MaterialPreview,
                channel_context: None,
            },
            UiPoint::new(10.0, 10.0),
        );
        assert!(state.status.contains("Assigned"));
        let base = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            document
                .scene()
                .entities
                .iter()
                .find(|entity| entity.id.as_deref() == Some("cube"))
                .and_then(|entity| entity.material_override.as_ref())
                .and_then(|material| material.base_color.clone())
                .expect("base colour override")
        };
        assert_eq!(base.mode, PbrChannelMode::Texture);
        assert_eq!(base.texture.as_deref(), Some("Art/Textures/plate.png"));

        // Invalid drop pairs are rejected without mutating the scene.
        let model_drag = AssetDrag {
            path: "Models/Test.glb".to_string(),
            kind: AssetKind::Model,
            start: UiPoint::ZERO,
            active: true,
        };
        perform_asset_drop(
            &mut world,
            &mut state,
            &model_drag,
            &DetectedDropTarget {
                kind: DropTargetKind::MaterialPreview,
                channel_context: None,
            },
            UiPoint::new(10.0, 10.0),
        );
        assert!(state.status.contains("Drop glTF models on the 3D viewport"));
        perform_asset_drop(
            &mut world,
            &mut state,
            &texture_drag,
            &DetectedDropTarget {
                kind: DropTargetKind::None,
                channel_context: None,
            },
            UiPoint::new(10.0, 10.0),
        );
        assert!(state.status.contains("Drop textures"));
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        assert!(document.scene().models.is_empty());
    }

    #[test]
    fn object_settings_hides_without_a_selection_and_deselect_clears_it() {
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
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        rebuild_inspector(&mut world, &mut state);
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        let visible = |world: &World, id: &str| {
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| {
                    store
                        .get_component(ui_entity(world, id).unwrap().index)
                        .cloned()
                })
                .and_then(|style| style.visible)
        };
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(false));
        assert_eq!(visible(&world, INSPECTOR_BODY), Some(false));
        assert!(
            ui_entity(&world, "editor_app_object_settings_empty").is_none(),
            "Object Settings is simply hidden when nothing is selected"
        );

        // Selecting an object shows it; the Deselect button clears selection
        // and hides the panel again.
        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select_one("cube");
        }
        state.inspector_signature.clear();
        rebuild_inspector(&mut world, &mut state);
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(true));
        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Character('d')],
                ..Default::default()
            },
        );
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary()
                .is_none()
        );
        rebuild_inspector(&mut world, &mut state);
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(false));
        assert_eq!(state.status, "Deselected");

        {
            let mut shell = world.get_resource_mut::<EditorShell>().unwrap();
            shell.select_one("cube");
        }
        state.inspector_signature.clear();
        rebuild_inspector(&mut world, &mut state);
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(true));
        handle_toolbar(&mut world, &mut state, OBJECT_SETTINGS_DESELECT_BUTTON);
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary()
                .is_none()
        );
        rebuild_inspector(&mut world, &mut state);
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(visible(&world, OBJECT_SETTINGS), Some(false));
    }

    #[test]
    fn scene_panel_frame_padding_follows_dock_floating_state() {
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
        let frame = ui_entity(&world, OUTLINER_FRAME).unwrap();
        let layout = world
            .get_component_store::<UiLayout>()
            .and_then(|store| store.get_component(frame.index).cloned())
            .unwrap();
        assert_eq!(
            layout.padding.top,
            ignit_ui::UiLengthPercentage::Length(4.0),
            "panel frames only keep their inner gutter; the layout engine reserves window chrome"
        );
        let computed = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        let outliner = computed(&world, OUTLINER);
        let search = computed(&world, SCENE_SEARCH);
        assert!(
            search.y >= outliner.y + ignit_ui::FLOATING_WINDOW_TITLE_HEIGHT - 0.5,
            "Scene search clears the window title bar: {outliner:?} vs {search:?}"
        );
    }

    #[test]
    fn object_settings_sizes_to_content_and_clamps_to_viewport() {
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
        let mut doc = starter_scene();
        doc.set_selection(ignit_editor::Selection::single("cube"));
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(doc), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        let computed = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        for _ in 0..4 {
            ignit_ui::update(&mut world, &mut text);
            rebuild_inspector(&mut world, &mut state);
            update_viewport_overlay(&mut world, &state, true);
        }
        ignit_ui::update(&mut world, &mut text);
        let settings = computed(&world, OBJECT_SETTINGS);
        let header = computed(&world, "editor_app_object_settings_header");
        let list = computed(&world, OBJECT_SETTINGS_LIST);
        let deselect = computed(&world, OBJECT_SETTINGS_DESELECT_BUTTON);
        let viewport = viewport_rect(&world).unwrap();
        assert!(
            deselect.height < header.height,
            "the deselect button box is shorter than the header: {deselect:?} vs {header:?}"
        );
        let expected = (16.0 + header.height + 4.0 + list.height + 8.0).min(viewport.height - 20.0);
        assert!(
            (settings.height - expected).abs() < 1.5,
            "Object Settings expands to its content: {} vs expected {expected}",
            settings.height
        );
        assert!(settings.width >= 360.0, "Z fields have room: {settings:?}");
        let z_field = computed(&world, "editor_app_inspector_scene.position.z");
        assert!(
            z_field.x + z_field.width <= settings.x + settings.width - 8.0 + 0.5,
            "Z field is not clipped by the panel: {z_field:?} in {settings:?}"
        );

        // A short viewport clamps the panel height and enables its scroll area.
        world.insert_resource(UiViewportRect {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 180.0,
            valid: true,
        });
        update_viewport_overlay(&mut world, &state, true);
        ignit_ui::update(&mut world, &mut text);
        let settings = computed(&world, OBJECT_SETTINGS);
        assert!(
            settings.height <= 160.0 + 0.5,
            "panel clamps to the viewport instead of overflowing: {settings:?}"
        );
        let scroll = world
            .get_component_store::<ignit_ui::UiScroll>()
            .and_then(|store| {
                store
                    .get_component(ui_entity(&world, OBJECT_SETTINGS_SCROLL).unwrap().index)
                    .copied()
            })
            .unwrap();
        assert!(
            scroll.content_size.height > scroll.viewport_size.height,
            "clamped Object Settings scrolls its overflow"
        );
    }

    #[test]
    fn transform_toolbar_tooltips_and_orientation_shortcuts() {
        let menus = editor_menus();
        let scene = menus.iter().find(|menu| menu.title == "Scene").unwrap();
        let orientation = scene
            .items
            .iter()
            .find(|item| item.label == "Transform Orientation")
            .unwrap();
        assert_eq!(orientation.children[0].shortcut.as_deref(), Some("4"));
        assert_eq!(orientation.children[1].shortcut.as_deref(), Some("5"));
        assert_eq!(orientation.children[2].shortcut.as_deref(), Some("6"));

        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut state = EditorAppState::default();
        for (key, expected) in [
            ('5', TransformOrientation::Local),
            ('6', TransformOrientation::View),
            ('4', TransformOrientation::World),
        ] {
            handle_shortcuts(
                &mut world,
                &mut state,
                &UiInputState {
                    keys_pressed: vec![UiKey::Character(key)],
                    ..Default::default()
                },
            );
            assert_eq!(state.scene_view.orientation, expected);
        }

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
        let base_state = EditorAppState::default();
        update_viewport_overlay(&mut world, &base_state, true);
        ignit_ui::update(&mut world, &mut text);
        let button_center = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            let rect = world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect;
            UiPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5)
        };
        let move_point = button_center(&world, "editor_app_tool_move");
        world.insert_resource(UiFrameInput(UiInputState {
            pointer: move_point,
            ..Default::default()
        }));
        let mut hover_state = EditorAppState::default();
        update_transform_tooltip(&mut world, &mut hover_state);
        let tooltip = ui_entity(&world, TRANSFORM_TOOLTIP).unwrap();
        let visible = |world: &World| {
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(tooltip.index).cloned())
                .and_then(|style| style.visible)
        };
        assert_eq!(visible(&world), Some(true));
        let text_of = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap();
            world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
                .unwrap_or_default()
        };
        assert!(text_of(&world, TRANSFORM_TOOLTIP).contains("Move (G)"));
        assert!(
            transform_tooltip_text("editor_app_orientation_view")
                .unwrap()
                .1
                .contains("(6)")
        );

        let local_point = button_center(&world, "editor_app_orientation_local");
        world.insert_resource(UiFrameInput(UiInputState {
            pointer: local_point,
            ..Default::default()
        }));
        update_transform_tooltip(&mut world, &mut hover_state);
        assert!(text_of(&world, TRANSFORM_TOOLTIP).contains("Local orientation (5)"));
        world.insert_resource(UiFrameInput(UiInputState {
            pointer: UiPoint::new(1.0, 1.0),
            ..Default::default()
        }));
        update_transform_tooltip(&mut world, &mut hover_state);
        assert_eq!(visible(&world), Some(false));
    }

    #[test]
    fn scene_panel_buttons_open_separate_add_and_import_dialogs() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        dock.top_inset = 44.0;
        dock.set_non_dockable(UiId::from(ADD_SHAPE_WINDOW), true);
        dock.set_non_dockable(UiId::from(IMPORT_MODEL_WINDOW), true);
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        for id in [
            OUTLINER_ADD_BUTTON,
            OUTLINER_IMPORT_BUTTON,
            SCENE_SEARCH,
            ADD_SHAPE_WINDOW,
            ADD_IMPORT_SHAPE_KIND,
            ADD_SHAPE_BUTTON,
            IMPORT_MODEL_WINDOW,
            ADD_IMPORT_ASSET_DROPDOWN,
            ADD_MATERIAL_EDITOR,
            ADD_IMPORT_BUTTON,
        ] {
            assert!(ui_entity(&world, id).is_some(), "missing {id}");
        }
        assert!(
            ui_entity(&world, "editor_app_preview_import_header").is_none(),
            "import controls must not remain under Model Preview"
        );
        let dock = world.get_resource::<UiDockState>().unwrap();
        assert!(dock.is_non_dockable(&UiId::from(ADD_SHAPE_WINDOW)));
        assert!(dock.is_non_dockable(&UiId::from(IMPORT_MODEL_WINDOW)));
        assert!(dock.dock_locked(&UiId::from(ADD_SHAPE_WINDOW)));
        drop(dock);
        let mut state = EditorAppState::default();
        sync_import_model_panel(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let visible = |world: &World, id: &str| {
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| {
                    store
                        .get_component(ui_entity(world, id).unwrap().index)
                        .cloned()
                })
                .and_then(|style| style.visible)
        };
        assert_eq!(visible(&world, ADD_SHAPE_WINDOW), Some(false));
        assert_eq!(visible(&world, IMPORT_MODEL_WINDOW), Some(false));

        handle_toolbar(&mut world, &mut state, OUTLINER_ADD_BUTTON);
        assert_eq!(visible(&world, ADD_SHAPE_WINDOW), Some(true));
        assert_eq!(visible(&world, IMPORT_MODEL_WINDOW), Some(false));
        assert_eq!(state.status, "Add Shape");
        let add_raise = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(ui_entity(&world, ADD_SHAPE_WINDOW).unwrap().index)
                    .map(|widget| widget.raise)
            })
            .unwrap();
        assert!(
            add_raise > 0,
            "opening a dialog raises it above other windows"
        );

        handle_toolbar(&mut world, &mut state, OUTLINER_IMPORT_BUTTON);
        assert_eq!(visible(&world, IMPORT_MODEL_WINDOW), Some(true));
        assert_eq!(state.status, "Import Model");
        let import_raise = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(ui_entity(&world, IMPORT_MODEL_WINDOW).unwrap().index)
                    .map(|widget| widget.raise)
            })
            .unwrap();
        assert!(import_raise > add_raise);
    }

    #[test]
    fn add_shape_creates_selected_shape_and_uses_object_settings() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let entity = world.spawn_entity();
        handle_events(
            &mut world,
            &mut state,
            &[
                UiEvent::ValueChanged {
                    entity,
                    id: ADD_IMPORT_SHAPE_KIND.into(),
                    value: "4".into(),
                },
                UiEvent::ValueChanged {
                    entity,
                    id: format!("{ADD_CHANNEL_PREFIX}base_color_value").into(),
                    value: "#FF0000FF".into(),
                },
            ],
        );
        assert!(matches!(state.add_shape, SceneShape::Cylinder { .. }));
        assert!(state.add_material.base_color.is_some());

        handle_toolbar(&mut world, &mut state, ADD_SHAPE_BUTTON);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        let entity = document.scene().entities.last().expect("new shape entity");
        assert!(matches!(
            entity.shape,
            SceneShape::Cylinder {
                radius: 0.5,
                height: 1.0,
                segments: 16
            }
        ));
        assert!(entity.material_override.is_none());
        assert!(document.scene().materials.contains_key(&entity.material));
        assert_eq!(document.selection().primary(), entity.id.as_deref());
        assert!(
            state.status.contains("Object Settings"),
            "status points at the adjustment panel"
        );
    }

    #[test]
    fn gltf_import_material_override_applies_to_every_reported_slot() {
        let mut document = starter_scene();
        let id = document.add_model_from_path("Models/Test.glb").unwrap();
        assert_eq!(document.selection().primary(), Some(id.as_str()));
        let material = PbrMaterialOverride {
            base_color: Some(PbrColorChannelOverride {
                mode: PbrChannelMode::Value,
                value: [0.2, 0.4, 0.6, 1.0],
                texture: None,
            }),
            ..Default::default()
        };
        let data = ModelPreviewData {
            path: "Models/Test.glb".into(),
            parts: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            materials: vec![
                MaterialPreview {
                    part: 0,
                    slot: 0,
                    name: Some("A".into()),
                    pbr: None,
                    embedded_textures: HashMap::new(),
                },
                MaterialPreview {
                    part: 0,
                    slot: 1,
                    name: Some("B".into()),
                    pbr: None,
                    embedded_textures: HashMap::new(),
                },
            ],
            bounds_min: [0.0; 3],
            bounds_max: [0.0; 3],
            errors: Vec::new(),
        };
        apply_material_override_to_selected_model(&mut document, &data, &material).unwrap();
        let overrides = &document.selected_model_entry().unwrap().material_overrides;
        assert_eq!(overrides.len(), 2);
        assert!(overrides.iter().all(|entry| entry.material == material));
    }

    #[test]
    fn transform_orientation_buttons_and_menu_update_the_viewport() {
        let menus = editor_menus();
        let scene = menus
            .iter()
            .find(|menu| menu.title == "Scene")
            .expect("Scene menu");
        let orientation = scene
            .items
            .iter()
            .find(|item| item.label == "Transform Orientation")
            .expect("orientation submenu");
        assert_eq!(orientation.children.len(), 3);
        assert_eq!(
            orientation.children[1].action.as_deref(),
            Some("scene.orientation.local")
        );

        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut state = EditorAppState::default();
        handle_menu_action(&mut world, &mut state, "scene.orientation.local");
        assert_eq!(state.scene_view.orientation, TransformOrientation::Local);
        assert!(state.status.contains("Local"));

        handle_toolbar(&mut world, &mut state, "editor_app_orientation_view");
        assert_eq!(state.scene_view.orientation, TransformOrientation::View);
        assert!(state.status.contains("View"));

        handle_toolbar(&mut world, &mut state, "editor_app_orientation_world");
        assert_eq!(state.scene_view.orientation, TransformOrientation::World);
    }

    #[test]
    fn hovering_inline_texture_thumbnail_shows_large_preview_and_hides_on_leave() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut editor = build_material_editor();
        editor.style.visible = Some(true);
        let mut root = UiDocumentNode::new(ROOT)
            .layout(UiLayout::column().size(600.0, 500.0))
            .child(
                UiDocumentNode::new("preview_scroll")
                    .layout(UiLayout::column().width_full().height_full())
                    .scroll()
                    .child(editor),
            )
            .child(preview_channel_zoom_node());
        root.view = Some(UiView::new(600.0, 500.0));
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        set_node_visible(&mut world, MODEL_PREVIEW_MATERIAL_EDITOR, true);
        set_node_visible(
            &mut world,
            "editor_app_preview_channel_base_color_preview",
            true,
        );
        let preview = ui_entity(&world, "editor_app_preview_channel_base_color_preview").unwrap();
        let _ = world.attach_component(&preview, UiImage::new("asset:Textures/demo.png"));
        ignit_ui::update(&mut world, &mut text);
        let preview_rect = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(preview.index).copied())
            .unwrap()
            .rect;
        let pointer = UiPoint::new(
            preview_rect.x + preview_rect.width * 0.5,
            preview_rect.y + preview_rect.height * 0.5,
        );
        world.insert_resource(UiFrameInput(UiInputState {
            pointer,
            ..Default::default()
        }));
        update_preview_channel_zoom(&mut world);
        let zoom = ui_entity(&world, PREVIEW_CHANNEL_ZOOM).unwrap();
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(zoom.index).cloned())
            .unwrap();
        assert_eq!(style.visible, Some(true));
        let image = world
            .get_component_store::<UiImage>()
            .and_then(|store| store.get_component(zoom.index).cloned())
            .unwrap();
        assert_eq!(image.texture, "asset:Textures/demo.png");
        ignit_ui::update(&mut world, &mut text);
        let zoom_rect = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(zoom.index).copied())
            .unwrap()
            .rect;
        assert_eq!(PREVIEW_CHANNEL_ZOOM_SIZE, 320.0);
        assert!((zoom_rect.width - PREVIEW_CHANNEL_ZOOM_SIZE).abs() < 0.5);
        assert!((zoom_rect.height - PREVIEW_CHANNEL_ZOOM_SIZE).abs() < 0.5);
        assert!(zoom_rect.x >= -0.5 && zoom_rect.x + zoom_rect.width <= 600.5);
        assert!(zoom_rect.y >= -0.5 && zoom_rect.y + zoom_rect.height <= 500.5);

        world.insert_resource(UiFrameInput(UiInputState {
            pointer: UiPoint::new(1.0, 1.0),
            ..Default::default()
        }));
        update_preview_channel_zoom(&mut world);
        let style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(zoom.index).cloned())
            .unwrap();
        assert_eq!(style.visible, Some(false));
    }

    #[test]
    fn material_channel_rows_fit_a_narrow_dock_column_and_hide_empty_texture_line() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut editor = build_material_editor();
        editor.style.visible = Some(true);
        let mut root = UiDocumentNode::new("narrow_root")
            .layout(UiLayout::column().size(354.0, 1400.0))
            .child(editor);
        root.view = Some(ignit_ui::UiView::new(354.0, 1400.0));
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        for (id, visible) in [
            ("editor_app_preview_channel_base_color_value", true),
            ("editor_app_preview_channel_base_color_texture", false),
            ("editor_app_preview_channel_base_color_preview", false),
        ] {
            set_node_visible(&mut world, id, visible);
        }
        ignit_ui::update(&mut world, &mut text);
        let computed = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            *world
                .get_component_store::<ignit_ui::UiComputed>()
                .unwrap()
                .get_component(entity.index)
                .unwrap()
        };
        let value_row = computed(&world, "editor_app_preview_channel_base_color_row").rect;
        let value_field = computed(&world, "editor_app_preview_channel_base_color_value").rect;
        let label = computed(&world, "editor_app_preview_channel_base_color_label").rect;
        let mode = computed(&world, "editor_app_preview_channel_base_color_mode").rect;
        assert!(
            value_row.height < 40.0,
            "value mode is one line: {value_row:?}"
        );
        for rect in [label, mode, value_field] {
            assert!(
                rect.x >= -0.5 && rect.x + rect.width <= 354.5,
                "control overflows narrow column: {rect:?}"
            );
        }

        for (id, visible) in [
            ("editor_app_preview_channel_base_color_value", false),
            ("editor_app_preview_channel_base_color_texture", true),
            ("editor_app_preview_channel_base_color_preview", true),
        ] {
            set_node_visible(&mut world, id, visible);
        }
        ignit_ui::update(&mut world, &mut text);
        let texture_row = computed(&world, "editor_app_preview_channel_base_color_row").rect;
        let texture_picker = computed(&world, "editor_app_preview_channel_base_color_texture").rect;
        let browse = computed(&world, "editor_app_preview_channel_base_color_browse").rect;
        let preview = computed(&world, "editor_app_preview_channel_base_color_preview").rect;
        assert!(
            texture_row.height < 40.0,
            "texture mode stays on one line: {texture_row:?}"
        );
        assert!(
            (preview.width - 24.0).abs() < 0.5 && (preview.height - 24.0).abs() < 0.5,
            "inline thumbnail is compact: {preview:?}"
        );
        for rect in [label, mode, texture_picker, browse, preview] {
            assert!(
                rect.x >= -0.5 && rect.x + rect.width <= 354.5,
                "texture control overflows narrow column: {rect:?}"
            );
        }
    }

    #[test]
    fn preview_edits_procgeo_entity_material_override() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.select_one("cube");
        world.insert_resource(shell);
        let entity = selected_proc_entity(&world).expect("selected cube");
        let data = inspect_proc_entity_preview(&entity);
        let mut state = EditorAppState {
            preview_data: Some(data),
            preview_selected_material: 0,
            ..Default::default()
        };
        apply_preview_channel_event(&mut world, &mut state, "base_color_value", "#FF8000FF");
        apply_preview_channel_event(&mut world, &mut state, "metallic_value", "0.75");
        {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            let override_ = document
                .scene()
                .entities
                .iter()
                .find(|entity| entity.id.as_deref() == Some("cube"))
                .and_then(|entity| entity.material_override.as_ref())
                .expect("entity material override");
            let base_color = override_.base_color.as_ref().unwrap();
            assert!((base_color.value[0] - 1.0).abs() < 1.0e-5);
            assert!((base_color.value[1] - srgb_to_linear_f32(128.0 / 255.0)).abs() < 1.0e-4);
            assert_eq!(base_color.mode, PbrChannelMode::Value);
            let metallic = override_.metallic.as_ref().unwrap();
            assert!((metallic.value - 0.75).abs() < 1.0e-5);
        }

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
                .scene()
                .entities
                .iter()
                .find(|entity| entity.id.as_deref() == Some("cube"))
                .unwrap()
                .material_override
                .is_none()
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
    fn preview_material_edits_and_fit_update_import_adjustments() {
        let mut world = World::new();
        let mut shell = EditorShell::new();
        let mut document = starter_scene();
        let id = document.add_model_from_path("Models/Test.glb").unwrap();
        shell.open_document(Box::new(document), None);
        shell.select_one(id);
        world.insert_resource(shell);
        let snapshot = PbrMaterialSnapshot {
            name: Some("Paint".into()),
            base_color: [0.8, 0.8, 0.8, 1.0],
            base_color_texture: None,
            metallic: 0.0,
            metallic_texture: None,
            roughness: 0.5,
            roughness_texture: None,
            normal_texture: None,
            occlusion: 1.0,
            occlusion_texture: None,
            emissive: [0.0, 0.0, 0.0, 1.0],
            emissive_texture: None,
            alpha_mode: PbrAlphaMode::Opaque,
            alpha_factor: 1.0,
            alpha_cutoff: 0.5,
            combined_metallic_roughness: false,
            orm_occlusion: false,
        };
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
                    pbr: Some(snapshot),
                    embedded_textures: Default::default(),
                }],
                bounds_min: [0.0, 0.0, 0.0],
                bounds_max: [2.0, 4.0, 6.0],
                errors: Vec::new(),
            }),
            preview_selected_material: 0,
            preview_target_size: ["4".into(), "3".into(), "6".into()],
            ..Default::default()
        };

        fit_selected_model(&mut world, &mut state);
        apply_preview_adjust_event(&mut world, &mut state, "pos_x", "3.5");
        apply_preview_adjust_event(&mut world, &mut state, "rot_y", "90");
        apply_preview_channel_event(&mut world, &mut state, "base_color_value", "#FF8000FF");
        apply_preview_channel_event(&mut world, &mut state, "metallic_value", "0.75");
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        let model = document.selected_model_entry().unwrap();
        // Import adjustments scale each axis to its target size and keep the
        // scene placement transform untouched.
        assert!((model.import_adjustments.scale[0] - 2.0).abs() < 1.0e-5);
        assert!((model.import_adjustments.scale[1] - 0.75).abs() < 1.0e-5);
        assert!((model.import_adjustments.scale[2] - 1.0).abs() < 1.0e-5);
        assert!((model.import_adjustments.position[0] - 3.5).abs() < 1.0e-5);
        assert!((model.import_adjustments.position[1]).abs() < 1.0e-5);
        assert!(
            (model.import_adjustments.rotation[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4
        );
        assert!(
            (model.import_adjustments.rotation[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4
        );
        assert!(model.transform.is_identity());
        assert_eq!(model.material_overrides.len(), 1);
        let override_material = &model.material_overrides[0].material;
        let base_color = override_material
            .base_color
            .as_ref()
            .expect("base colour override");
        assert!((base_color.value[0] - 1.0).abs() < 1.0e-5);
        assert!((base_color.value[1] - srgb_to_linear_f32(128.0 / 255.0)).abs() < 1.0e-4);
        assert_eq!(base_color.mode, PbrChannelMode::Value);
        let metallic = override_material
            .metallic
            .as_ref()
            .expect("metallic override");
        assert!((metallic.value - 0.75).abs() < 1.0e-5);
        drop(shell);

        reset_selected_import_adjustments(&mut world, &mut state);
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
                .import_adjustments
                .is_identity()
        );
        assert_eq!(
            document
                .selected_model_entry()
                .unwrap()
                .material_overrides
                .len(),
            1
        );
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
        assert!(keep.contains(&UiId::from(PROJECT_EXPLORER)));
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

        world.insert_resource(ignit_scene_editor::SceneGizmoLines {
            lines: vec![[0.0; 6], [1.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        });
        set_editor_visible(&mut world, &mut state, true);
        set_editor_visible(&mut world, &mut state, false);

        assert!(
            world
                .get_resource::<ignit_scene_editor::SceneGizmoLines>()
                .unwrap()
                .lines
                .is_empty(),
            "hiding the editor must clear the viewport gizmo overlay"
        );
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
    fn scene_audio_entries_list_edit_and_preview_in_the_app() {
        use ignit_editor::PropertyValue;

        let mut document = starter_scene();
        let source_id = document.add_audio_source(ignit_procgeo::scene::SceneAudioSource {
            clip: "Audio/room_ambience.wav".into(),
            label: Some("Room ambience".into()),
            position: [30.0, 2.0, 0.0],
            looping: true,
            ..Default::default()
        });
        let zone_id = document.add_audio_zone(ignit_procgeo::scene::SceneAudioZone {
            label: Some("Audio room".into()),
            position: [30.0, 5.0, 0.0],
            trigger: Some(ignit_procgeo::scene::SceneAudioTrigger {
                clip: "Audio/room_enter.wav".into(),
                mode: ignit_procgeo::scene::SceneAudioTriggerMode::EveryEnter,
                ..Default::default()
            }),
            ..Default::default()
        });
        let scene = document.scene().clone();

        let mut world = World::new();
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(document), None);
        shell.select_one(source_id.clone());
        shell
            .set_property("scene.audio_source.volume", PropertyValue::Number(0.4))
            .unwrap();
        let outliner = shell.outliner();
        assert!(outliner.iter().any(|item| item.id == source_id));
        assert!(outliner.iter().any(|item| item.id == zone_id));
        assert!(
            shell
                .properties()
                .iter()
                .any(|property| { property.id == "scene.audio_source.position.x" })
        );
        assert_eq!(
            vector_group_for("scene.audio_source.position.x"),
            Some(("scene.audio_source.position.", "Position"))
        );
        assert_eq!(
            vector_group_for("scene.audio_zone.rotation_euler.y"),
            Some(("scene.audio_zone.rotation_euler.", "Rotation"))
        );
        world.insert_resource(shell);

        let mut state = EditorAppState::default();
        state.scene_view.sync(&mut world, &scene, 1);
        let source_components = state.scene_view.object_component_names(&world, &source_id);
        assert!(source_components.contains(&"AudioSource".to_string()));
        let zone_components = state.scene_view.object_component_names(&world, &zone_id);
        assert!(zone_components.contains(&"AudioZone".to_string()));
        assert!(zone_components.contains(&"AudioZoneTrigger".to_string()));
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        assert!(
            (document
                .scene()
                .audio_sources
                .iter()
                .find(|source| source.id.as_deref() == Some(source_id.as_str()))
                .unwrap()
                .volume
                - 0.4)
                .abs()
                < 1.0e-6
        );
    }

    #[test]
    fn color_picker_swatch_opens_and_edits_object_material() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        let mut shell = EditorShell::new();
        let _ui = shell.open_document(Box::new(starter_ui()), None);
        let scene = shell.open_document(Box::new(starter_scene()), None);
        assert!(shell.activate(scene));
        let entity = shell.outliner().first().expect("starter floor").id.clone();
        shell.select_one(entity);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        rebuild_inspector(&mut world, &mut state);

        let input_id = format!("{INSPECTOR_PREFIX}scene.material.albedo");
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
        let paint_order = world
            .get_component_store::<UiPaintOrder>()
            .and_then(|store| store.get_component(panel.index).map(|order| order.0));
        assert!(
            paint_order.is_some_and(|order| order > 1_000_000_000),
            "the color picker must paint above scene/editor windows"
        );
        ensure_physics_icon_texture(&mut world);
        sync_preview_embedded_textures(&mut world, None);
        let has_wheel;
        let has_physics_icon;
        {
            let textures = world.get_resource::<UiEmbeddedTextures>().unwrap();
            has_wheel = textures.0.contains_key(color_picker::WHEEL_TEXTURE_KEY);
            has_physics_icon = textures.0.contains_key(PHYSICS_ICON_TEXTURE_KEY);
        }
        assert!(
            has_wheel,
            "preview texture refreshes must keep the color wheel texture"
        );
        assert!(
            has_physics_icon,
            "preview texture refreshes must keep the physics icon texture"
        );

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::ValueChanged {
                entity: Entity::new(0, 0),
                id: format!("{COLOR_PICKER_PREFIX}_blue").into(),
                value: "0.5".into(),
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
        assert!((color[2] - 0.5).abs() < 1.0e-6);

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::ValueChanged {
                entity: Entity::new(0, 0),
                id: input_id.clone().into(),
                value: "#FF0000FF".into(),
            }],
        );
        assert_eq!(
            state
                .color_picker
                .as_ref()
                .expect("picker stays open")
                .color,
            [1.0, 0.0, 0.0, 1.0]
        );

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
    fn inspector_events_edit_and_undo_the_active_document() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut shell = EditorShell::new();
        let ui = shell.open_document(Box::new(starter_ui()), None);
        let _scene = shell.open_document(Box::new(starter_scene()), None);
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
        let mut state = EditorAppState::default();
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

    fn test_editor_world() -> World {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = default_layout();
        dock.host = Some(ROOT.into());
        world.insert_resource(dock);
        world.insert_resource(UiViewportRect::full(1440.0, 900.0));
        world.insert_resource(EngineEvents::default());
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        world
    }

    fn temp_document_path(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "ignit-editor-app-{}-{}-{label}",
            std::process::id(),
            DocumentId::next().0
        ))
    }

    #[test]
    fn document_modes_are_detected_by_extension() {
        assert_eq!(
            EditorDocumentMode::from_path("Assets/Scenes/demo.ui.ron"),
            EditorDocumentMode::Ui
        );
        assert_eq!(
            EditorDocumentMode::from_path("Assets/Scenes/demo.ui.yaml"),
            EditorDocumentMode::Ui
        );
        assert_eq!(
            EditorDocumentMode::from_path("Assets/Scenes/demo.ron"),
            EditorDocumentMode::Scene3d
        );
        assert_eq!(
            EditorDocumentMode::from_path("Assets/Scenes/demo.scene2d.ron"),
            EditorDocumentMode::Scene2d
        );
        assert!(EditorDocumentMode::Ui.is_ui());
        assert!(EditorDocumentMode::Scene3d.is_scene());
        assert!(EditorDocumentMode::Scene2d.is_scene());
    }

    #[test]
    fn opening_documents_from_paths_creates_and_reuses_tabs_without_breaking_on_errors() {
        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();

        let scene_path = temp_document_path("scene.ron");
        std::fs::write(&scene_path, starter_scene().to_ron().unwrap()).unwrap();
        let ui_path = temp_document_path("demo.ui.ron");
        std::fs::write(&ui_path, starter_ui().to_ron().unwrap()).unwrap();
        let invalid_path = temp_document_path("broken.ui.ron");
        std::fs::write(&invalid_path, "this is not valid ron [[[").unwrap();

        let scene = open_document_from_path(&mut world, &mut state, scene_path.to_str().unwrap())
            .expect("scene opens");
        let scene_again =
            open_document_from_path(&mut world, &mut state, scene_path.to_str().unwrap())
                .expect("existing tab is reused");
        assert_eq!(scene, scene_again);
        let ui = open_document_from_path(&mut world, &mut state, ui_path.to_str().unwrap())
            .expect("ui opens");
        assert_ne!(scene, ui);
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            2
        );
        assert_eq!(
            world.get_resource::<EditorShell>().unwrap().active_id(),
            Some(ui)
        );

        assert!(
            open_document_from_path(&mut world, &mut state, invalid_path.to_str().unwrap())
                .is_err()
        );
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            2,
            "a failed load must not close or add tabs"
        );
        assert_eq!(
            world.get_resource::<EditorShell>().unwrap().active_id(),
            Some(ui),
            "a failed load keeps the active tab"
        );

        let _ = std::fs::remove_file(scene_path);
        let _ = std::fs::remove_file(ui_path);
        let _ = std::fs::remove_file(invalid_path);
    }

    #[test]
    fn logical_asset_document_paths_resolve_into_assets_for_saving() {
        let rel = format!(
            "ignit_editor_resolve_{}_{}.ron",
            std::process::id(),
            DocumentId::next().0
        );
        let disk_path = Path::new("Assets").join(&rel);
        std::fs::create_dir_all(disk_path.parent().unwrap()).unwrap();
        std::fs::write(&disk_path, starter_scene().to_ron().unwrap()).unwrap();
        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        open_document_from_path(&mut world, &mut state, &rel).expect("logical asset path opens");
        let shell = world.get_resource::<EditorShell>().unwrap();
        let id = shell.active_id().unwrap();
        let expected = disk_path.to_string_lossy().into_owned();
        assert_eq!(shell.document_path(id), Some(expected.as_str()));
        assert!(
            !Path::new(&rel).exists(),
            "opening must not create a project-root copy"
        );
        drop(shell);
        let _ = std::fs::remove_file(&disk_path);
        let _ = std::fs::remove_file(&rel);
    }

    #[test]
    fn tabs_keep_per_document_view_state_and_tear_down_inactive_previews() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene_id = shell.open_document(Box::new(starter_scene()), None);
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        sync_center(&mut world, &mut state);
        assert_ne!(state.scene_view.revision(), u64::MAX);
        state.scene_view.orbit.distance = 13.5;
        state.outliner_expanded.insert("floor".to_string());

        let ui_id = open_document_in_tab(&mut world, &mut state, Box::new(starter_ui()), None);
        assert_eq!(state.scene_view.revision(), u64::MAX);
        assert!(
            state
                .views
                .get(&scene_id)
                .and_then(|view| view.scene_view.as_ref())
                .is_some_and(|view| (view.orbit.distance - 13.5).abs() < 1.0e-6)
        );
        assert!(
            state
                .views
                .get(&scene_id)
                .is_some_and(|view| view.outliner_expanded.contains("floor"))
        );

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .preview_mut()
            .set_zoom(1.75);
        state.outliner_expanded.insert("screen".to_string());
        sync_center(&mut world, &mut state);
        assert!(!state.ui_roots.is_empty());
        ignit_ui::update(&mut world, &mut text);

        assert!(activate_document_tab(&mut world, &mut state, scene_id));
        assert!((state.scene_view.orbit.distance - 13.5).abs() < 1.0e-6);
        assert!(state.outliner_expanded.contains("floor"));
        assert!(
            state.ui_roots.is_empty(),
            "inactive UI preview is torn down"
        );
        assert_eq!(state.ui_revision, u64::MAX);
        let ui_view = state.views.get(&ui_id).expect("ui view state");
        assert!((ui_view.preview.zoom - 1.75).abs() < 1.0e-6);
        assert!(ui_view.outliner_expanded.contains("screen"));

        assert!(activate_document_tab(&mut world, &mut state, ui_id));
        let shell = world.get_resource::<EditorShell>().unwrap();
        assert!((shell.preview().zoom - 1.75).abs() < 1.0e-6);
        assert!(state.outliner_expanded.contains("screen"));
        assert_eq!(
            state.scene_view.revision(),
            u64::MAX,
            "scene viewport content is torn down while a UI tab is active"
        );
    }

    #[test]
    fn mode_specific_chrome_follows_the_active_tab() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene_id = shell.open_document(Box::new(starter_scene()), None);
        let ui_id = shell.open_document(Box::new(starter_ui()), None);
        assert!(shell.activate(scene_id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let visible = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap();
            world.get_component_store::<UiStyle>().and_then(|store| {
                store
                    .get_component(entity.index)
                    .and_then(|style| style.visible)
            })
        };

        rebuild_inspector(&mut world, &mut state);
        assert_eq!(visible(&world, OUTLINER_ACTIONS), Some(true));
        assert_eq!(visible(&world, INSPECTOR_BODY), Some(false));

        assert!(activate_document_tab(&mut world, &mut state, ui_id));
        rebuild_inspector(&mut world, &mut state);
        assert_eq!(visible(&world, OUTLINER_ACTIONS), Some(false));
        assert_eq!(visible(&world, INSPECTOR_BODY), Some(true));

        assert!(activate_document_tab(&mut world, &mut state, scene_id));
        rebuild_inspector(&mut world, &mut state);
        assert_eq!(visible(&world, OUTLINER_ACTIONS), Some(true));
        assert_eq!(visible(&world, INSPECTOR_BODY), Some(false));
    }

    #[test]
    fn dirty_tab_close_prompts_and_cancel_save_discard_behave() {
        let mut world = test_editor_world();
        let path = temp_document_path("dirty.ron");
        let mut shell = EditorShell::new();
        let scene_id = shell.open_document(
            Box::new(starter_scene()),
            Some(path.to_string_lossy().into_owned()),
        );
        shell.run_command(EditorCommand::AddItem).unwrap();
        assert!(shell.active_document().unwrap().is_dirty());
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        assert!(request_close_document(&mut world, &mut state, scene_id));
        assert!(state.unsaved_prompt.is_some());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            1
        );
        // Cancel preserves the dirty document.
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_CANCEL.into(),
            }],
        );
        assert!(state.unsaved_prompt.is_none());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            1
        );
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .active_document()
                .unwrap()
                .is_dirty()
        );

        // Save writes the document and closes it.
        assert!(request_close_document(&mut world, &mut state, scene_id));
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_SAVE.into(),
            }],
        );
        assert!(state.unsaved_prompt.is_none());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            0
        );
        assert!(path.exists(), "Save must write the document");
        let reloaded = SceneEditorDocument::load(&path).expect("saved scene parses");
        assert_eq!(reloaded.scene().entities.len(), 3);
        let _ = std::fs::remove_file(&path);

        // Discard closes without writing.
        let discard_path = temp_document_path("discard.ron");
        let mut shell = EditorShell::new();
        let scene_id = shell.open_document(
            Box::new(starter_scene()),
            Some(discard_path.to_string_lossy().into_owned()),
        );
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        assert!(request_close_document(&mut world, &mut state, scene_id));
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_DISCARD.into(),
            }],
        );
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            0
        );
        assert!(!discard_path.exists());
    }

    #[test]
    fn failed_save_keeps_the_unsaved_dialog_and_document_open() {
        let mut world = test_editor_world();
        let blocked = temp_document_path("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        let mut shell = EditorShell::new();
        let scene_id = shell.open_document(
            Box::new(starter_scene()),
            Some(blocked.to_string_lossy().into_owned()),
        );
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        assert!(request_close_document(&mut world, &mut state, scene_id));
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_SAVE.into(),
            }],
        );
        assert!(state.unsaved_prompt.is_some(), "failed save keeps prompt");
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            1
        );
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .active_document()
                .unwrap()
                .is_dirty()
        );
        let dialog = ui_entity(&world, UNSAVED_DIALOG).unwrap();
        let visible = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(dialog.index)
                .and_then(|style| style.visible)
        });
        assert_eq!(visible, Some(true));
        let _ = std::fs::remove_dir_all(&blocked);
    }

    #[test]
    fn aggregate_exit_prompt_saves_or_discards_all_and_cancel_keeps_workspace() {
        let mut world = test_editor_world();
        let path = temp_document_path("exit.ron");
        let mut shell = EditorShell::new();
        shell.open_document(
            Box::new(starter_scene()),
            Some(path.to_string_lossy().into_owned()),
        );
        shell.run_command(EditorCommand::AddItem).unwrap();
        shell.open_document(Box::new(starter_ui()), None);
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        request_exit(&mut world, &mut state);
        assert!(matches!(
            state.unsaved_prompt.as_ref().map(|prompt| &prompt.action),
            Some(UnsavedAction::Exit)
        ));
        let label = world
            .get_component_store::<UiText>()
            .and_then(|store| {
                let entity = ui_entity(&world, &format!("{UNSAVED_SAVE}_label"))?;
                store
                    .get_component(entity.index)
                    .map(|text| text.value.clone())
            })
            .unwrap_or_default();
        assert_eq!(label, "Save All");
        let save_button = ui_entity(&world, UNSAVED_SAVE).unwrap();
        assert!(
            world
                .get_component_store::<UiText>()
                .and_then(|store| store.get_component(save_button.index).map(|_| ()))
                .is_none(),
            "button text must live on the child label, not the button node"
        );
        let widget_label = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store
                    .get_component(save_button.index)
                    .map(|widget| match &widget.spec {
                        ignit_ui::UiWidgetSpec::Button { label } => label.clone(),
                        _ => String::new(),
                    })
            })
            .unwrap_or_default();
        assert_eq!(widget_label, "Save All");
        assert!(world.get_resource::<EngineEvents>().unwrap().0.is_empty());

        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_CANCEL.into(),
            }],
        );
        assert!(state.unsaved_prompt.is_none());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            2
        );
        assert!(world.get_resource::<EngineEvents>().unwrap().0.is_empty());

        // Discard All closes the tabs and requests application exit.
        request_exit(&mut world, &mut state);
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_DISCARD.into(),
            }],
        );
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            0
        );
        assert!(matches!(
            world.get_resource::<EngineEvents>().unwrap().0.as_slice(),
            [EngineEvent::RequestClose]
        ));
        assert!(!path.exists());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn window_close_interceptor_prompts_only_when_visible_and_dirty() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let _id = shell.open_document(Box::new(starter_scene()), None);
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        world.insert_resource(EditorAppState {
            visible: false,
            ..Default::default()
        });
        assert!(
            !intercept_close_request(&mut world),
            "hidden editor overlays do not block window close"
        );
        let mut state = EditorAppState::default();
        world.insert_resource(state.clone());
        assert!(
            intercept_close_request(&mut world),
            "visible dirty editor prompts before closing"
        );
        state = world.get_resource::<EditorAppState>().unwrap().clone();
        cancel_unsaved_prompt(&mut world, &mut state);
        world.insert_resource(state);
        assert!(intercept_close_request(&mut world));
        let state = world.get_resource::<EditorAppState>().unwrap();
        assert!(state.unsaved_prompt.is_some());
        assert!(
            world
                .get_resource::<CursorGrabState>()
                .is_none_or(|grab| !grab.0),
            "the exit prompt releases a grabbed cursor"
        );
        let dialog = ui_entity(&world, UNSAVED_DIALOG).unwrap();
        let open = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| {
                store.get_component(dialog.index).map(|widget| {
                    matches!(&widget.spec, ignit_ui::UiWidgetSpec::Modal { open: true })
                })
            })
            .unwrap_or(false);
        assert!(open);
        assert!(
            world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    let entity = ui_entity(&world, &format!("{UNSAVED_DISCARD}_label"))?;
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
                .is_some_and(|text| text == "Discard All"),
            "exit prompt updates the discard label once"
        );
        assert!(
            world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    let entity = ui_entity(&world, &format!("{UNSAVED_SAVE}_label"))?;
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
                .is_some_and(|text| text == "Save All")
        );
    }

    #[test]
    fn unsaved_prompt_releases_a_grabbed_cursor() {
        let mut world = test_editor_world();
        world.insert_resource(CursorGrabState(true));
        let mut shell = EditorShell::new();
        shell.open_document(Box::new(starter_scene()), None);
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        request_exit(&mut world, &mut state);
        assert!(state.unsaved_prompt.is_some());
        assert!(!world.get_resource::<CursorGrabState>().unwrap().0);
        let events = &world.get_resource::<EngineEvents>().unwrap().0;
        assert!(
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::CursorGrabbed(false)))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::CursorVisible(true)))
        );
    }

    #[test]
    fn project_explorer_double_click_opens_scene_and_ui_tabs() {
        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        let scene_path = temp_document_path("explorer.ron");
        let ui_path = temp_document_path("explorer.ui.ron");
        std::fs::write(&scene_path, starter_scene().to_ron().unwrap()).unwrap();
        std::fs::write(&ui_path, starter_ui().to_ron().unwrap()).unwrap();

        for (index, (path, kind)) in [
            (&scene_path, AssetKind::Scene),
            (&ui_path, AssetKind::UiDocument),
        ]
        .into_iter()
        .enumerate()
        {
            let path_str = path.to_string_lossy().into_owned();
            state.project_grid = vec![ProjectExplorerItem::File(
                crate::project_explorer::AssetEntry {
                    path: path_str.clone(),
                    name: path.file_name().unwrap().to_string_lossy().into_owned(),
                    kind,
                },
            )];
            state.last_explorer_click = None;
            state.project_selected = None;
            let id = format!("{PROJECT_EXPLORER_CARD_PREFIX}0");
            assert!(handle_project_explorer_action(&mut world, &mut state, &id));
            assert_eq!(
                world
                    .get_resource::<EditorShell>()
                    .unwrap()
                    .document_count(),
                index,
                "single click only selects"
            );
            assert_eq!(state.project_selected.as_deref(), Some(path_str.as_str()));
            assert!(handle_project_explorer_action(&mut world, &mut state, &id));
            assert_eq!(
                world
                    .get_resource::<EditorShell>()
                    .unwrap()
                    .document_count(),
                index + 1
            );
        }
        let _ = std::fs::remove_file(scene_path);
        let _ = std::fs::remove_file(ui_path);
    }

    #[test]
    fn all_in_one_two_d_physics_scene_opens_in_the_two_d_editor() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Examples/all-in-one/Assets/Scenes/physics_2d.ron");
        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        open_document_from_path(&mut world, &mut state, path.to_str().unwrap())
            .expect("AiO 2D physics scene opens");
        sync_center(&mut world, &mut state);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .expect("loaded as 2D editor document");
        assert_eq!(document.scene().shapes.len(), 14);
        assert!(document.scene().camera.is_some());
        assert!(document.scene().physics.is_some());
        assert!(world.get_resource::<ActiveCamera2D>().is_some());
    }

    #[test]
    fn default_settings_start_without_forcing_two_documents() {
        let settings = EditorAppSettings::default();
        assert!(settings.initial_document.is_none());
    }

    #[test]
    fn viewport_tabs_show_titles_dirty_markers_close_buttons_and_activate_tabs() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = shell.open_document(Box::new(starter_scene()), None);
        let ui = shell.open_document(Box::new(starter_ui()), None);
        assert!(shell.activate(scene));
        shell.run_command(EditorCommand::AddItem).unwrap();
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        rebuild_viewport_tabs(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        let documents = world.get_resource::<EditorShell>().unwrap().documents();
        for document in &documents {
            let tab = format!("{DOC_TAB_PREFIX}{}", document.id.0);
            let close = format!("{DOC_TAB_CLOSE_PREFIX}{}", document.id.0);
            assert!(ui_entity(&world, &tab).is_some(), "missing tab {tab}");
            assert!(ui_entity(&world, &close).is_some(), "missing close {close}");
            let label_id = format!("{tab}_label");
            let label = ui_entity(&world, &label_id).unwrap();
            let text_value = world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    store
                        .get_component(label.index)
                        .map(|text| text.value.clone())
                })
                .unwrap_or_default();
            assert!(text_value.contains(&document.title));
            if document.dirty {
                assert!(text_value.contains('●'));
            }
        }
        let scene_tab = format!("{DOC_TAB_PREFIX}{}", scene.0);
        let ui_tab = format!("{DOC_TAB_PREFIX}{}", ui.0);
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: ui_tab.into(),
            }],
        );
        assert_eq!(
            world.get_resource::<EditorShell>().unwrap().active_id(),
            Some(ui)
        );
        // Dirty tab close opens the prompt instead of closing.
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: format!("{DOC_TAB_CLOSE_PREFIX}{}", scene.0).into(),
            }],
        );
        assert!(state.unsaved_prompt.is_some());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            2
        );
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: UNSAVED_CANCEL.into(),
            }],
        );
        assert!(state.unsaved_prompt.is_none());

        // Clean UI tab closes without a prompt.
        handle_events(
            &mut world,
            &mut state,
            &[UiEvent::Click {
                entity: Entity::new(0, 0),
                id: format!("{DOC_TAB_CLOSE_PREFIX}{}", ui.0).into(),
            }],
        );
        assert!(state.unsaved_prompt.is_none());
        assert_eq!(
            world.get_resource::<EditorShell>().unwrap().active_id(),
            Some(scene)
        );
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .document_count(),
            1
        );
        let _ = scene_tab;
    }

    fn temp_editor_dir(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "ignit-editor-app-dir-{}-{}-{label}",
            std::process::id(),
            DocumentId::next().0
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn node_style_visible(world: &World, id: &str) -> Option<bool> {
        ui_entity(world, id).and_then(|entity| {
            world
                .get_component_store::<UiStyle>()
                .and_then(|store| store.get_component(entity.index).map(|style| style.visible))
                .flatten()
        })
    }

    #[test]
    fn opens_unified_two_d_and_ui_documents_by_content_kind() {
        let directory = temp_editor_dir("unified-kinds");
        let scene_path = directory.join("level.ron");
        let scene = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("crate".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [2.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            ..ignit_2d::Scene2D::default()
        };
        std::fs::write(
            &scene_path,
            SceneDocument::scene_2d(scene).to_ron().unwrap(),
        )
        .unwrap();
        let ui_path = directory.join("hud.ron");
        std::fs::write(
            &ui_path,
            SceneDocument::ui(starter_ui().document().clone())
                .to_ron()
                .unwrap(),
        )
        .unwrap();

        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        let scene_id =
            open_document_from_path(&mut world, &mut state, scene_path.to_str().unwrap())
                .expect("2D scene opens");
        assert_eq!(
            document_mode(&world, scene_id),
            Some(EditorDocumentMode::Scene2d)
        );
        let ui_id = open_document_from_path(&mut world, &mut state, ui_path.to_str().unwrap())
            .expect("unified UI scene opens");
        assert_eq!(document_mode(&world, ui_id), Some(EditorDocumentMode::Ui));
        assert_eq!(
            world.get_resource::<EditorShell>().unwrap().active_id(),
            Some(ui_id)
        );
        assert_eq!(
            open_document_from_path(&mut world, &mut state, scene_path.to_str().unwrap()).unwrap(),
            scene_id,
            "the same path reuses its tab"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn scene2d_tab_previews_picks_moves_and_outlines_shapes() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("box".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [2.0, 2.0],
                transform: ignit_2d::Scene2DTransform::from_translation([0.0, 0.0]),
                color: [1.0, 0.0, 0.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        assert_eq!(state.scene2d_preview_entities.len(), 1);
        assert!(state.scene2d_camera.is_some());
        assert!(world.get_resource::<ActiveCamera2D>().is_some());

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one("box");
        update_scene2d_selection_outline(&mut world, &state);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_SELECTION_OUTLINE),
            Some(true)
        );

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::none());
        sync_center(&mut world, &mut state);
        let viewport = viewport_rect(&world).expect("viewport");
        let center = UiPoint::new(
            viewport.x + viewport.width * 0.5,
            viewport.y + viewport.height * 0.5,
        );
        let mut input = UiInputState {
            pointer: center,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        handle_scene2d_input(&mut world, &mut state, &input);
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("box")
        );
        assert!(state.scene2d_view.drag.is_some());
        let moved = UiPoint::new(center.x + 100.0, center.y);
        input.pointer = moved;
        input.primary_pressed = false;
        handle_scene2d_input(&mut world, &mut state, &input);
        input.primary_down = false;
        input.primary_released = true;
        handle_scene2d_input(&mut world, &mut state, &input);
        let position = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<Scene2DEditorDocument>()
                .unwrap();
            document.scene().shape("box").unwrap().transform.position
        };
        assert!((position[0] - 1.0).abs() < 1.0e-4, "{position:?}");
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .active_document()
                .unwrap()
                .is_dirty()
        );
        update_scene2d_selection_outline(&mut world, &state);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_SELECTION_OUTLINE),
            Some(true)
        );
    }

    #[test]
    fn scene2d_parented_shapes_preview_and_drag_in_world_space() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            groups: vec![ignit_2d::Scene2DGroup {
                id: Some("group".into()),
                label: Some("Rig".into()),
                transform: ignit_2d::Scene2DTransform::from_translation([5.0, 0.0]),
            }],
            parents: vec![ignit_2d::Scene2DParent {
                child: "child".into(),
                parent: "group".into(),
            }],
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("child".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                transform: ignit_2d::Scene2DTransform::from_translation([1.0, 0.0]),
                color: [1.0, 0.0, 0.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        let entity = state.scene2d_preview_entities[0];
        let transform = {
            let store = world.get_component_store::<Transform2D>().unwrap();
            store
                .get_component(entity.index)
                .cloned()
                .expect("preview transform")
        };
        assert!((transform.position.x - 6.0).abs() < 1e-4);
        assert!(transform.position.y.abs() < 1e-4);

        let viewport = viewport_rect(&world).expect("viewport");
        let (width, height) = scene2d_viewport_size(viewport);
        let center_screen = scene2d_camera(&state.scene2d_view).world_to_screen(
            cgmath::Point2::new(6.0, 0.0),
            width,
            height,
        );
        let pointer = UiPoint::new(viewport.x + center_screen.x, viewport.y + center_screen.y);
        let mut input = UiInputState {
            pointer,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        handle_scene2d_input(&mut world, &mut state, &input);
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("child")
        );
        assert!(state.scene2d_view.drag.is_some());
        input.pointer = UiPoint::new(pointer.x + 100.0, pointer.y);
        input.primary_pressed = false;
        handle_scene2d_input(&mut world, &mut state, &input);
        input.primary_down = false;
        input.primary_released = true;
        handle_scene2d_input(&mut world, &mut state, &input);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        let local = document.scene().shape("child").unwrap().transform.position;
        assert!((local[0] - 2.0).abs() < 1e-4, "{local:?}");
        assert!((local[1]).abs() < 1e-4, "{local:?}");
        assert!(
            (document.scene().world_transform("child").unwrap().position[0] - 7.0).abs() < 1e-4
        );
    }

    #[test]
    fn scene2d_add_shape_dialog_creates_parented_shape_and_validates() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            groups: vec![ignit_2d::Scene2DGroup {
                id: Some("group".into()),
                label: Some("Rig".into()),
                transform: ignit_2d::Scene2DTransform::from_translation([4.0, 2.0]),
            }],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        shell.select_one("group");
        world.insert_resource(shell);
        let mut state = EditorAppState {
            add_shape_2d: AddShape2DState {
                kind: 3,
                edges: "8".into(),
                width: "2.5".into(),
                height: "1.5".into(),
                color: "#FF0000FF".into(),
                label: "Octagon".into(),
            },
            ..Default::default()
        };
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_BUTTON);
        assert!(
            state.status.contains("Added 2D Octagon"),
            "{}",
            state.status
        );
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.scene().shapes.len(), 1);
        let shape = document.scene().shapes[0].clone();
        assert_eq!(shape.label.as_deref(), Some("Octagon"));
        assert_eq!(
            shape.shape,
            ignit_2d::Scene2DShapeKind::Polygon { edges: 8 }
        );
        assert_eq!(shape.size, [2.5, 1.5]);
        assert_eq!(shape.color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(shape.transform.position, [-4.0, -2.0]);
        assert_eq!(
            document
                .scene()
                .world_transform(shape.id.as_deref().unwrap())
                .unwrap()
                .position,
            [state.scene2d_view.eye[0], state.scene2d_view.eye[1]]
        );
        let shape_id = shape.id.unwrap();
        assert_eq!(document.scene().parent_of(&shape_id), Some("group"));
        assert_eq!(shell.selection().primary(), Some(shape_id.as_str()));
        drop(shell);
        assert!(world.get_resource::<EditorShell>().unwrap().can_undo());
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .undo()
            .unwrap();
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!(document.scene().shapes.is_empty());
        drop(shell);

        // Invalid dimensions are rejected without changing the document.
        state.add_shape_2d.width = "-1".into();
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_BUTTON);
        assert!(state.status.contains("positive"), "{}", state.status);
        assert!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<Scene2DEditorDocument>()
                .unwrap()
                .scene()
                .shapes
                .is_empty()
        );
    }

    #[test]
    fn repeated_2d_and_3d_shape_adds_stay_in_the_selected_group() {
        // 2D: the first add selects the new shape; the next add should treat
        // the shape's parent group as the insertion target.
        let mut world = World::new();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            groups: vec![ignit_2d::Scene2DGroup {
                id: Some("group".into()),
                label: Some("Rig".into()),
                transform: ignit_2d::Scene2DTransform::from_translation([4.0, 2.0]),
            }],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        shell.select_one("group");
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_BUTTON);
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_BUTTON);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.scene().shapes.len(), 2);
        for shape in &document.scene().shapes {
            let shape_id = shape.id.as_deref().unwrap();
            assert_eq!(document.scene().parent_of(shape_id), Some("group"));
            let world_position = document.scene().world_transform(shape_id).unwrap().position;
            assert!(world_position[0].abs() < 1e-4, "{world_position:?}");
            assert!(world_position[1].abs() < 1e-4, "{world_position:?}");
        }

        // 3D: adding while a group is selected parents the entity and keeps
        // the authored world placement.
        let mut world = World::new();
        let mut document = starter_scene();
        document.add_group(ignit_procgeo::scene::SceneGroup {
            id: Some("rig".into()),
            label: Some("Rig".into()),
            transform: ignit_procgeo::scene::TransformDef {
                position: [5.0, 0.0, 0.0],
                ..Default::default()
            },
        });
        document.set_selection(Selection::single("rig"));
        let mut shell = EditorShell::new();
        let id = shell.open_document(Box::new(document), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState {
            add_shape: default_add_shape("Cube"),
            ..Default::default()
        };
        let target = state.scene_view.placement_target();
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_BUTTON);
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_BUTTON);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        let added: Vec<_> = document
            .scene()
            .entities
            .iter()
            .filter(|entity| {
                entity
                    .id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("shape"))
            })
            .collect();
        assert_eq!(added.len(), 2);
        for entity in added {
            let id = entity.id.as_deref().unwrap();
            assert_eq!(document.scene().parent_of(id), Some("rig"));
            let world_position = document.scene().world_transform(id).unwrap().position;
            assert!((world_position[0] - target.x).abs() < 1e-4);
            assert!((world_position[1] - target.y).abs() < 1e-4);
            assert!((world_position[2] - target.z).abs() < 1e-4);
        }
    }

    #[test]
    fn outliner_context_menu_opens_and_groups_moves_and_deletes() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            groups: vec![ignit_2d::Scene2DGroup {
                id: Some("rig".into()),
                label: Some("Rig".into()),
                transform: ignit_2d::Scene2DTransform::from_translation([4.0, 2.0]),
            }],
            shapes: vec![
                ignit_2d::Scene2DShape {
                    id: Some("child".into()),
                    label: Some("Child".into()),
                    transform: ignit_2d::Scene2DTransform::from_translation([0.0, 0.0]),
                    ..ignit_2d::Scene2DShape::default()
                },
                ignit_2d::Scene2DShape {
                    id: Some("other".into()),
                    label: Some("Other".into()),
                    transform: ignit_2d::Scene2DTransform::from_translation([2.0, 0.0]),
                    ..ignit_2d::Scene2DShape::default()
                },
            ],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        rebuild_outliner(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);

        set_node_visible(&mut world, MODEL_PREVIEW, false);
        ignit_ui::update(&mut world, &mut text);
        let child_index = state
            .outliner_map
            .iter()
            .position(|id| id == "child")
            .expect("child row");
        let child_row = ui_entity(&world, &format!("{OUTLINER_PREFIX}{child_index}")).unwrap();
        let child_rect = world
            .get_component_store::<UiComputed>()
            .and_then(|store| store.get_component(child_row.index).copied())
            .expect("row rect")
            .rect;
        let pointer = UiPoint::new(
            child_rect.x + child_rect.width * 0.5,
            child_rect.y + child_rect.height * 0.5,
        );
        update_outliner_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer,
                secondary_pressed: true,
                secondary_down: true,
                ..Default::default()
            },
        );
        assert!(state.outliner_context_menu.is_some());
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("child")
        );
        assert_eq!(
            node_style_visible(&world, OUTLINER_CONTEXT_MENU),
            Some(true)
        );
        for action in [
            OUTLINER_CONTEXT_ADD,
            OUTLINER_CONTEXT_ADD_GROUP,
            OUTLINER_CONTEXT_GROUP,
            OUTLINER_CONTEXT_DELETE,
        ] {
            assert!(ui_entity(&world, action).is_some(), "missing {action}");
        }
        assert!(ui_entity(&world, &format!("{OUTLINER_CONTEXT_MOVE_GROUP_PREFIX}rig")).is_some());

        // Right-clicking an already selected row preserves a multi-selection,
        // which lets the context action group them together.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::multiple(["child", "other"]));
        state.outliner_selection = Selection::none();
        update_outliner_context_menu(
            &mut world,
            &mut state,
            &UiInputState {
                pointer,
                secondary_pressed: true,
                secondary_down: true,
                ..Default::default()
            },
        );
        handle_toolbar(&mut world, &mut state, OUTLINER_CONTEXT_GROUP);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.scene().groups.len(), 2);
        let new_group = document.scene().groups[1].id.clone().unwrap();
        assert_eq!(
            document.scene().parent_of("child"),
            Some(new_group.as_str())
        );
        assert_eq!(
            document.scene().parent_of("other"),
            Some(new_group.as_str())
        );
        assert_eq!(
            document.scene().world_transform("other").unwrap().position,
            [2.0, 0.0]
        );
        drop(shell);

        // Move into a group and delete use the same context actions.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::single("child"));
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{OUTLINER_CONTEXT_MOVE_GROUP_PREFIX}rig"),
        );
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.scene().parent_of("child"), Some("rig"));
        assert_eq!(
            document.scene().world_transform("child").unwrap().position,
            [0.0, 0.0]
        );
        drop(shell);

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::single("other"));
        handle_toolbar(&mut world, &mut state, OUTLINER_CONTEXT_DELETE);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!(document.scene().shape("other").is_none());
        drop(shell);

        let groups_before = world
            .get_resource::<EditorShell>()
            .unwrap()
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .groups
            .len();
        handle_toolbar(&mut world, &mut state, OUTLINER_CONTEXT_ADD_GROUP);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let groups_after = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .scene()
            .groups
            .len();
        assert_eq!(groups_after, groups_before + 1);
    }

    #[test]
    fn shape_dialogs_open_above_object_settings_inside_the_viewport() {
        let mut world = test_editor_world();
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);
        let viewport = viewport_rect(&world).expect("viewport");
        set_overlay_layout(
            &mut world,
            OBJECT_SETTINGS,
            viewport.x + 10.0,
            viewport.y + viewport.height - 150.0,
            372.0,
            130.0,
        );
        set_node_visible(&mut world, OBJECT_SETTINGS, true);
        ignit_ui::update(&mut world, &mut text);
        let settings = ui_entity(&world, OBJECT_SETTINGS)
            .and_then(|entity| {
                world
                    .get_component_store::<UiComputed>()
                    .and_then(|store| store.get_component(entity.index).copied())
            })
            .expect("object settings rect")
            .rect;
        let mut state = EditorAppState::default();

        show_add_shape_window(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let rect = ui_entity(&world, ADD_SHAPE_WINDOW)
            .and_then(|entity| {
                world
                    .get_component_store::<UiComputed>()
                    .and_then(|store| store.get_component(entity.index).copied())
            })
            .expect("add shape rect")
            .rect;
        assert!(
            rect.x > 420.0,
            "dialog must not hide behind the Scene panel"
        );
        assert!(rect.x >= viewport.x && rect.x + rect.width <= viewport.x + viewport.width + 0.5);
        assert!(rect.y >= viewport.y && rect.y + rect.height <= viewport.y + viewport.height + 0.5);
        assert!(
            rect.y + rect.height <= settings.y - 8.0 + 0.5,
            "3D dialog should fit above Object Settings: {rect:?} vs {settings:?}"
        );

        show_add_shape_2d_window(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let rect = ui_entity(&world, ADD_SHAPE_2D_WINDOW)
            .and_then(|entity| {
                world
                    .get_component_store::<UiComputed>()
                    .and_then(|store| store.get_component(entity.index).copied())
            })
            .expect("add 2d shape rect")
            .rect;
        assert!(
            rect.x > 420.0,
            "dialog must not hide behind the Scene panel"
        );
        assert!(rect.x >= viewport.x && rect.x + rect.width <= viewport.x + viewport.width + 0.5);
        assert!(rect.y >= viewport.y && rect.y + rect.height <= viewport.y + viewport.height + 0.5);
        let overlaps_settings = rect.x < settings.x + settings.width
            && rect.x + rect.width > settings.x
            && rect.y < settings.y + settings.height
            && rect.y + rect.height > settings.y;
        assert!(
            !overlaps_settings,
            "2D dialog should move beside Object Settings when it cannot fit above: {rect:?} vs {settings:?}"
        );
    }

    #[test]
    fn scene2d_outliner_add_and_scene_menu_open_the_2d_dialog() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(Scene2DEditorDocument::new(ignit_2d::Scene2D::default())),
            None,
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        handle_toolbar(&mut world, &mut state, OUTLINER_ADD_BUTTON);
        assert_eq!(state.status, "Add 2D Shape");
        state.status.clear();
        handle_menu_action(&mut world, &mut state, "scene.add_shape");
        assert_eq!(state.status, "Add 2D Shape");
        handle_menu_action(&mut world, &mut state, "scene.add_2d_camera");
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!(document.scene().camera.is_some());
        drop(shell);
        handle_menu_action(&mut world, &mut state, "scene.add_2d_physics");
        handle_menu_action(&mut world, &mut state, "editor.add_group");
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!(document.scene().physics.is_some());
        assert_eq!(document.scene().groups.len(), 1);
        drop(shell);
        handle_toolbar(&mut world, &mut state, OUTLINER_GROUP_BUTTON);
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_GROUP_BUTTON);
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_CAMERA_BUTTON);
        handle_toolbar(&mut world, &mut state, ADD_SHAPE_2D_PHYSICS_BUTTON);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.scene().groups.len(), 3);
        assert!(document.scene().camera.is_some());
        assert!(document.scene().physics.is_some());
    }

    #[test]
    fn scene3d_preview_shows_a_nested_2d_layer_in_a_corner_viewport() {
        let directory = temp_editor_dir("nested-2d-preview");
        let root_path = directory.join("root.ron");
        let child_path = directory.join("child2d.ron");
        let child = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("panel".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            camera: Some(ignit_2d::Scene2DCamera::orthographic_at([0.0, 0.0], 64.0)),
            background: Some([0.2, 0.25, 0.3, 1.0]),
            ..ignit_2d::Scene2D::default()
        };
        std::fs::write(
            &child_path,
            SceneDocument::scene_2d(child).to_ron().unwrap(),
        )
        .unwrap();
        let root = SceneDocument::scene_3d(starter_scene().scene().clone()).with_layer(
            ignit_scene_document::SceneLayer::new("preview2d", "child2d.ron"),
        );
        std::fs::write(&root_path, root.to_ron().unwrap()).unwrap();

        let mut world = test_editor_world();
        let mut document = SceneEditorDocument::from_scene_document(root).unwrap();
        document.set_path(root_path.to_string_lossy().into_owned());
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(document),
            Some(root_path.to_string_lossy().into_owned()),
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        let composed = state
            .scene_layer_composed
            .as_ref()
            .expect("composed layer scene");
        let overlay = composed.scene_2d.as_ref().expect("nested 2D overlay");
        assert_eq!(overlay.shapes.len(), 1);
        assert_eq!(state.scene2d_preview_entities.len(), 1);
        assert_eq!(
            world
                .get_resource::<ignit_2d::Scene2DBatch>()
                .unwrap()
                .background,
            Some([0.2, 0.25, 0.3, 1.0])
        );
        let viewport = *world
            .get_resource::<ignit_2d::Scene2DViewport>()
            .expect("2D overlay viewport");
        assert!(!viewport.is_full());
        assert_eq!(
            node_style_visible(&world, SCENE_LAYER_2D_OUTLINE),
            Some(true)
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn scene_layer_drop_requires_matching_scene_kind() {
        let directory = temp_editor_dir("layer-kind");
        let root_path = directory.join("root.ron");
        std::fs::write(
            &root_path,
            SceneDocument::scene_2d(ignit_2d::Scene2D::default())
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        let child_2d = directory.join("child2d.ron");
        std::fs::write(
            &child_2d,
            SceneDocument::scene_2d(ignit_2d::Scene2D::default())
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        let child_3d = directory.join("child3d.ron");
        std::fs::write(
            &child_3d,
            SceneDocument::scene_3d(starter_scene().scene().clone())
                .to_ron()
                .unwrap(),
        )
        .unwrap();

        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(Scene2DEditorDocument::new(ignit_2d::Scene2D::default())),
            Some(root_path.to_string_lossy().into_owned()),
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();

        let error = add_scene_layer_from_path(&mut world, &mut state, "child3d.ron").unwrap_err();
        assert!(error.contains("3D scene"), "{error}");
        add_scene_layer_from_path(&mut world, &mut state, "child2d.ron").unwrap();
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert_eq!(document.layers().len(), 1);
        drop(shell);

        // A 2D layer is also accepted under a 3D root so the showcase can be
        // nested as a corner preview.
        let root_3d_path = directory.join("root3d.ron");
        let root_3d = SceneDocument::scene_3d(starter_scene().scene().clone());
        std::fs::write(&root_3d_path, root_3d.to_ron().unwrap()).unwrap();
        let mut document = SceneEditorDocument::from_scene_document(root_3d).unwrap();
        document.set_path(root_3d_path.to_string_lossy().into_owned());
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(document),
            Some(root_3d_path.to_string_lossy().into_owned()),
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        add_scene_layer_from_path(&mut world, &mut state, "child2d.ron").unwrap();
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<SceneEditorDocument>()
            .unwrap();
        assert_eq!(document.layers().len(), 1);
        drop(shell);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn scene2d_background_and_scene_camera_preview_are_live() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("box".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [2.0, 2.0],
                color: [1.0, 0.0, 0.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            camera: Some(ignit_2d::Scene2DCamera::perspective(
                [0.0, 0.0, 5.0],
                45.0,
                0.1,
                100.0,
            )),
            background: Some([0.2, 0.3, 0.4, 1.0]),
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        assert_eq!(state.scene2d_view.camera_mode, Scene2DCameraMode::Scene);
        assert_eq!(
            world
                .get_resource::<ignit_2d::Scene2DBatch>()
                .unwrap()
                .background,
            Some([0.2, 0.3, 0.4, 1.0])
        );
        let camera = world
            .get_component_store::<Camera2DComponent>()
            .and_then(|store| {
                store
                    .get_component(state.scene2d_camera.unwrap().index)
                    .cloned()
            })
            .unwrap();
        assert!(matches!(camera.0, Camera2D::Perspective { .. }));
        assert_eq!(
            node_style_visible(&world, SCENE_2D_CAMERA_MARKER),
            Some(false)
        );
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one(ignit_scene_document::SCENE_2D_CAMERA_ID);
        sync_center(&mut world, &mut state);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_CAMERA_MARKER),
            Some(false),
            "the scene camera marker is hidden while viewing through the camera"
        );

        // Editing the camera property updates the live preview camera.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .set_property(
                "scene2d.camera.eye.z",
                ignit_editor::PropertyValue::Number(8.0),
            )
            .unwrap();
        sync_center(&mut world, &mut state);
        let camera = world
            .get_component_store::<Camera2DComponent>()
            .and_then(|store| {
                store
                    .get_component(state.scene2d_camera.unwrap().index)
                    .cloned()
            })
            .unwrap();
        assert!(matches!(
            camera.0,
            Camera2D::Perspective { eye, .. } if (eye.z - 8.0).abs() < 1e-4
        ));

        // Picking works through the perspective camera.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::none());
        let viewport = viewport_rect(&world).unwrap();
        let (width, height) = scene2d_viewport_size(viewport);
        let center = scene2d_active_camera(&world, &state.scene2d_view).world_to_screen(
            cgmath::Point2::new(0.0, 0.0),
            width,
            height,
        );
        let pointer = UiPoint::new(viewport.x + center.x, viewport.y + center.y);
        let mut input = UiInputState {
            pointer,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        handle_scene2d_input(&mut world, &mut state, &input);
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("box")
        );
        input.primary_down = false;
        input.primary_released = true;
        handle_scene2d_input(&mut world, &mut state, &input);

        // The View menu toggle switches to the editor camera and back.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one(ignit_scene_document::SCENE_2D_CAMERA_ID);
        handle_menu_action(&mut world, &mut state, "view.scene2d_camera");
        assert_eq!(state.scene2d_view.camera_mode, Scene2DCameraMode::Editor);
        sync_center(&mut world, &mut state);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_CAMERA_MARKER),
            Some(true),
            "the selected scene camera is marked in the editor camera view"
        );
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::none());
        sync_center(&mut world, &mut state);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_CAMERA_MARKER),
            Some(false),
            "the scene camera marker is hidden when nothing is selected"
        );
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one(ignit_scene_document::SCENE_2D_CAMERA_ID);
        let camera = world
            .get_component_store::<Camera2DComponent>()
            .and_then(|store| {
                store
                    .get_component(state.scene2d_camera.unwrap().index)
                    .cloned()
            })
            .unwrap();
        assert!(matches!(camera.0, Camera2D::Orthographic { .. }));
        handle_menu_action(&mut world, &mut state, "view.scene2d_camera");
        assert_eq!(state.scene2d_view.camera_mode, Scene2DCameraMode::Scene);

        // Leaving the 2D tab clears the background.
        clear_scene2d_preview(&mut world, &mut state);
        assert_eq!(
            world
                .get_resource::<ignit_2d::Scene2DBatch>()
                .unwrap()
                .background,
            None
        );
    }

    #[test]
    fn scene2d_physics_markers_publish_collider_outlines() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![
                ignit_2d::Scene2DShape {
                    id: Some("solid".into()),
                    shape: ignit_2d::Scene2DShapeKind::Rect,
                    size: [2.0, 1.0],
                    physics: Some(ignit_2d::Scene2DPhysics::default()),
                    ..ignit_2d::Scene2DShape::default()
                },
                ignit_2d::Scene2DShape {
                    id: Some("trigger".into()),
                    shape: ignit_2d::Scene2DShapeKind::Circle,
                    size: [1.0, 1.0],
                    physics: Some(ignit_2d::Scene2DPhysics {
                        sensor: true,
                        collider: ignit_2d::Scene2DCollider::Ball { radius: 0.5 },
                        ..ignit_2d::Scene2DPhysics::default()
                    }),
                    ..ignit_2d::Scene2DShape::default()
                },
            ],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        {
            let lines = world
                .get_resource::<ignit_scene_editor::SceneScreenLines>()
                .expect("marker lines");
            assert!(
                lines
                    .segments
                    .iter()
                    .any(|segment| segment[4] > 0.9 && segment[5] > 0.6 && segment[6] < 0.5)
            );
            assert!(
                lines
                    .segments
                    .iter()
                    .any(|segment| segment[4] < 0.5 && segment[5] > 0.7)
            );
            assert!(
                lines.segments.len() >= 28,
                "four cuboid edges plus 24 ball edges"
            );
        }
        clear_scene2d_preview(&mut world, &mut state);
        clear_scene2d_markers(&mut world);
        assert!(
            world
                .get_resource::<ignit_scene_editor::SceneScreenLines>()
                .is_some_and(|lines| lines.segments.is_empty())
        );
    }

    #[test]
    fn scene2d_orientation_toolbar_shrinks_and_physics_toggle_is_available() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(Scene2DEditorDocument::new(ignit_2d::Scene2D::default())),
            None,
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        let mut text = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut text);

        let rect = |world: &World, id: &str| {
            let entity = ui_entity(world, id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiComputed>()
                .and_then(|store| store.get_component(entity.index).copied())
                .unwrap()
                .rect
        };
        let orientation = rect(&world, ORIENTATION_TOOLBAR);
        assert!(
            (orientation.width - ORIENTATION_TOOLBAR_2D_WIDTH).abs() <= 0.5,
            "2D orientation toolbar should not reserve space for the hidden View button: {orientation:?}"
        );
        let physics = rect(&world, PHYSICS_TOOLBAR);
        assert!(
            physics.x >= orientation.x + orientation.width + 4.0,
            "physics toolbar sits after the orientation toolbar: {orientation:?} vs {physics:?}"
        );
        assert_eq!(
            node_style_visible(&world, &format!("{ORIENTATION_BUTTON_PREFIX}view")),
            Some(false)
        );
        let icon_entity = ui_entity(&world, &format!("{PHYSICS_TOGGLE}_icon")).unwrap();
        let texture = world
            .get_component_store::<UiImage>()
            .and_then(|store| {
                store
                    .get_component(icon_entity.index)
                    .map(|image| image.texture.clone())
            })
            .expect("physics icon image component");
        assert_eq!(texture, PHYSICS_ICON_TEXTURE_KEY);
        let icon_rect = rect(&world, &format!("{PHYSICS_TOGGLE}_icon"));
        let button_rect = rect(&world, PHYSICS_TOGGLE);
        assert!(
            (icon_rect.x + icon_rect.width * 0.5 - (button_rect.x + button_rect.width * 0.5)).abs()
                <= 0.5
                && (icon_rect.y + icon_rect.height * 0.5
                    - (button_rect.y + button_rect.height * 0.5))
                    .abs()
                    <= 0.5,
            "physics icon should be centered in its button: {icon_rect:?} vs {button_rect:?}"
        );
        ensure_physics_icon_texture(&mut world);
        let embedded = world
            .get_resource::<UiEmbeddedTextures>()
            .and_then(|textures| textures.0.get(PHYSICS_ICON_TEXTURE_KEY).cloned())
            .expect("embedded physics icon texture");
        assert_eq!((embedded.width, embedded.height), (48, 48));
        assert!(
            embedded
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 200),
            "physics icon texture must contain visible ink"
        );
        assert_eq!(
            embedded.pixels[3], 0,
            "physics icon corners stay transparent"
        );

        state.scene2d_physics_playing = true;
        update_viewport_overlay(&mut world, &state, true);
        let button = ui_entity(&world, PHYSICS_TOGGLE).unwrap();
        let background = world.get_component_store::<UiStyle>().and_then(|store| {
            store
                .get_component(button.index)
                .and_then(|style| style.background.clone())
        });
        assert_eq!(background, Some(UiColor::token("accent")));
    }

    #[test]
    fn hiding_editor_clears_scene2d_overlays_and_preview() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("box".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                physics: Some(ignit_2d::Scene2DPhysics::default()),
                ..ignit_2d::Scene2DShape::default()
            }],
            background: Some([0.1, 0.2, 0.3, 1.0]),
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        shell.select_one("box");
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        assert!(
            !world
                .get_resource::<ignit_scene_editor::SceneScreenLines>()
                .unwrap()
                .segments
                .is_empty()
        );
        assert_eq!(
            node_style_visible(&world, SCENE_2D_SELECTION_OUTLINE),
            Some(true)
        );

        set_editor_visible(&mut world, &mut state, false);
        assert_eq!(
            node_style_visible(&world, SCENE_2D_SELECTION_OUTLINE),
            Some(false)
        );
        assert_eq!(
            node_style_visible(&world, SCENE_2D_CAMERA_MARKER),
            Some(false)
        );
        assert!(
            world
                .get_resource::<ignit_scene_editor::SceneScreenLines>()
                .is_some_and(|lines| lines.segments.is_empty())
        );
        let batch = world.get_resource::<ignit_2d::Scene2DBatch>().unwrap();
        assert!(batch.background.is_none());
        assert!(batch.batch.is_empty());
    }

    #[cfg(feature = "physics3d")]
    #[test]
    fn scene3d_physics_preview_steps_and_restores_without_mutating_document() {
        use ignit_procgeo::scene::{
            EntityDescriptor, SceneMaterial, SceneMotion, ScenePhysics, SceneShape, TransformDef,
        };

        let mut world = test_editor_world();
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "red",
            SceneMaterial::Color {
                albedo: [0.8, 0.2, 0.2, 1.0],
                metallic: 0.0,
                roughness: 0.7,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: Some(ScenePhysics {
                motion: SceneMotion::Static,
                ..ScenePhysics::default()
            }),
            id: Some("ground".into()),
            label: Some("Ground".into()),
            shape: SceneShape::Plane {
                size: [10.0, 10.0],
                subdivisions: 1,
            },
            material: "red".into(),
            transform: TransformDef::default(),
            material_override: None,
        });
        scene.add_entity(EntityDescriptor {
            physics: Some(ScenePhysics {
                motion: SceneMotion::Dynamic,
                ..ScenePhysics::default()
            }),
            id: Some("falling".into()),
            label: Some("Falling".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "red".into(),
            transform: TransformDef {
                position: [0.0, 3.0, 0.0],
                ..Default::default()
            },
            material_override: None,
        });
        let mut shell = EditorShell::new();
        let id = shell.open_document(Box::new(SceneEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);

        handle_toolbar(&mut world, &mut state, PHYSICS_TOGGLE);
        assert!(state.scene3d_physics_playing, "{}", state.status);
        assert!(state.status.contains("2 bodies"), "{}", state.status);

        for _ in 0..30 {
            physics_preview::step_preview_3d(
                &mut world,
                &mut state.scene_view,
                state.scene3d_physics_playing,
                1.0 / 60.0,
            );
        }
        let preview_entity = state
            .scene_view
            .preview_model_entity("falling")
            .expect("preview entity");
        let position = world
            .get_component_store::<ignit_ecs_bridge::ModelInstances>()
            .and_then(|store| {
                store
                    .get_component(preview_entity.index)
                    .and_then(|instances| instances.0.values().next().copied())
            })
            .expect("preview instance")
            .position;
        assert!(
            position.y < 2.9,
            "preview should fall without mutating the document: {position:?}"
        );

        {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap();
            let entity = document
                .scene()
                .entities
                .iter()
                .find(|entity| entity.id.as_deref() == Some("falling"))
                .unwrap();
            assert_eq!(entity.transform.position, [0.0, 3.0, 0.0]);
        }

        handle_toolbar(&mut world, &mut state, PHYSICS_TOGGLE);
        assert!(!state.scene3d_physics_playing);
        sync_center(&mut world, &mut state);
        let restored = world
            .get_component_store::<ignit_ecs_bridge::ModelInstances>()
            .and_then(|store| {
                store
                    .get_component(preview_entity.index)
                    .and_then(|instances| instances.0.values().next().copied())
            })
            .expect("preview instance after restore")
            .position;
        assert!((restored.y - 3.0).abs() < 1e-4, "{restored:?}");
    }

    #[cfg(feature = "physics3d")]
    #[test]
    fn scene3d_physics_preview_pauses_live_host_world() {
        use ignit_physics_3d::{
            Collider3D, ColliderShape3D, PhysicsPaused3D, PhysicsWorld3D, RigidBody3D,
        };

        let mut world = test_editor_world();
        world.insert_resource(PhysicsWorld3D::new());
        let body = world.spawn_bundle((
            RigidBody3D::dynamic(),
            Collider3D::new(ColliderShape3D::ball(0.5)),
            ignit_ecs_bridge::Position(cgmath::Point3::new(0.0, 4.0, 0.0)),
            ignit_ecs_bridge::Rotation(cgmath::Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        assert!(world.is_valid(&body));
        let mut shell = EditorShell::new();
        let id = shell.open_document(Box::new(starter_scene()), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        assert_eq!(physics_preview::host_body_count_3d(&world), 1);

        handle_toolbar(&mut world, &mut state, PHYSICS_TOGGLE);
        assert!(state.scene3d_physics_playing, "{}", state.status);
        assert!(state.status.contains("1 body"), "{}", state.status);
        assert!(
            world
                .get_resource::<PhysicsPaused3D>()
                .is_none_or(|paused| !paused.0)
        );

        handle_toolbar(&mut world, &mut state, PHYSICS_TOGGLE);
        assert!(!state.scene3d_physics_playing);
        assert!(state.status.contains("paused"), "{}", state.status);
        assert_eq!(
            world
                .get_resource::<PhysicsPaused3D>()
                .map(|paused| paused.0),
            Some(true)
        );
    }

    #[test]
    fn scene2d_physics_preview_feature_gate_is_reported() {
        if physics_preview::available() {
            return;
        }
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let id = shell.open_document(
            Box::new(Scene2DEditorDocument::new(ignit_2d::Scene2D::default())),
            None,
        );
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        handle_menu_action(&mut world, &mut state, "scene.physics2d.play");
        assert!(state.status.contains("physics2d"), "{}", state.status);
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn scene2d_physics_preview_steps_and_resets_without_mutating_document() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("falling".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                transform: ignit_2d::Scene2DTransform::from_translation([0.0, 3.0]),
                physics: Some(ignit_2d::Scene2DPhysics {
                    motion: ignit_2d::Scene2DMotion::Dynamic,
                    ..ignit_2d::Scene2DPhysics::default()
                }),
                ..ignit_2d::Scene2DShape::default()
            }],
            physics: Some(ignit_2d::Scene2DPhysicsSettings::default()),
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        for _ in 0..30 {
            handle_menu_action(&mut world, &mut state, "scene.physics2d.step");
        }
        let entity = state.scene2d_preview_entities[0];
        let preview_position = {
            let transforms = world.get_component_store::<Transform2D>().unwrap();
            transforms.get_component(entity.index).unwrap().position
        };
        assert!(
            preview_position.y < 2.9,
            "preview should fall: {preview_position:?}"
        );
        {
            let shell = world.get_resource::<EditorShell>().unwrap();
            let document = shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<Scene2DEditorDocument>()
                .unwrap();
            assert_eq!(
                document
                    .scene()
                    .shape("falling")
                    .unwrap()
                    .transform
                    .position,
                [0.0, 3.0],
                "simulation must not mutate authored scene data"
            );
        }
        handle_menu_action(&mut world, &mut state, "scene.physics2d.reset");
        let restored = {
            let transforms = world.get_component_store::<Transform2D>().unwrap();
            transforms.get_component(entity.index).unwrap().position
        };
        assert!((restored.y - 3.0).abs() < 1e-4, "{restored:?}");
        assert!(!state.scene2d_physics_playing);
    }

    #[test]
    fn scene2d_gizmo_drag_moves_selection_and_supports_modal_transforms() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![
                ignit_2d::Scene2DShape {
                    id: Some("a".into()),
                    shape: ignit_2d::Scene2DShapeKind::Rect,
                    size: [1.0, 1.0],
                    ..ignit_2d::Scene2DShape::default()
                },
                ignit_2d::Scene2DShape {
                    id: Some("b".into()),
                    shape: ignit_2d::Scene2DShapeKind::Rect,
                    size: [1.0, 1.0],
                    transform: ignit_2d::Scene2DTransform::from_translation([2.0, 0.0]),
                    ..ignit_2d::Scene2DShape::default()
                },
            ],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        shell.select(Selection::multiple(["a", "b"]));
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        let viewport = viewport_rect(&world).unwrap();
        let document = world
            .get_resource::<EditorShell>()
            .unwrap()
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .clone();
        let camera = scene2d_active_camera(&world, &state.scene2d_view);
        let geometry = scene2d_gizmo_geometry(&document, &state.scene2d_view, &camera, viewport)
            .expect("gizmo geometry");
        assert_eq!(
            scene2d_gizmo_hit(
                &document,
                &state.scene2d_view,
                &camera,
                viewport,
                geometry.x_end
            ),
            Some(Scene2DGizmoHandle::MoveX)
        );
        let pointer = UiPoint::new(
            viewport.x + geometry.x_end[0],
            viewport.y + geometry.x_end[1],
        );
        let mut input = UiInputState {
            pointer,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        handle_scene2d_input(&mut world, &mut state, &input);
        assert!(state.scene2d_view.gizmo_drag.is_some());
        input.pointer = UiPoint::new(pointer.x + 50.0, pointer.y);
        input.primary_pressed = false;
        handle_scene2d_input(&mut world, &mut state, &input);
        input.primary_down = false;
        input.primary_released = true;
        handle_scene2d_input(&mut world, &mut state, &input);
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!((document.scene().world_transform("a").unwrap().position[0] - 0.5).abs() < 1e-4);
        assert!((document.scene().world_transform("b").unwrap().position[0] - 2.5).abs() < 1e-4);
        assert!(shell.can_undo());
        drop(shell);

        // Modal G/X/2/Enter moves the selected pair again.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select(Selection::multiple(["a", "b"]));
        let key = |character| UiInputState {
            keys_pressed: vec![UiKey::Character(character)],
            ..Default::default()
        };
        handle_shortcuts(&mut world, &mut state, &key('g'));
        assert!(state.scene2d_view.modal.is_some());
        handle_shortcuts(&mut world, &mut state, &key('x'));
        handle_shortcuts(&mut world, &mut state, &key('2'));
        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Enter],
                ..Default::default()
            },
        );
        assert!(state.scene2d_view.modal.is_none());
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        assert!((document.scene().world_transform("a").unwrap().position[0] - 2.5).abs() < 1e-4);
        drop(shell);

        // Modal rotate and scale.
        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .select_one("a");
        handle_shortcuts(&mut world, &mut state, &key('r'));
        handle_shortcuts(&mut world, &mut state, &key('9'));
        handle_shortcuts(&mut world, &mut state, &key('0'));
        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Enter],
                ..Default::default()
            },
        );
        handle_shortcuts(&mut world, &mut state, &key('s'));
        handle_shortcuts(&mut world, &mut state, &key('1'));
        handle_shortcuts(&mut world, &mut state, &key('.'));
        handle_shortcuts(&mut world, &mut state, &key('5'));
        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Enter],
                ..Default::default()
            },
        );
        let shell = world.get_resource::<EditorShell>().unwrap();
        let document = shell
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap();
        let shape = document.scene().shape("a").unwrap();
        assert!(
            (shape.transform.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "{shape:?}"
        );
        assert!((shape.transform.scale[0] - 1.5).abs() < 1e-4);
    }

    #[test]
    fn scene2d_tools_focus_and_isolate_work_from_shortcuts_and_toolbar() {
        let mut world = test_editor_world();
        let mut shell = EditorShell::new();
        let scene = ignit_2d::Scene2D {
            shapes: vec![
                ignit_2d::Scene2DShape {
                    id: Some("a".into()),
                    shape: ignit_2d::Scene2DShapeKind::Rect,
                    size: [1.0, 1.0],
                    transform: ignit_2d::Scene2DTransform::from_translation([3.0, 4.0]),
                    ..ignit_2d::Scene2DShape::default()
                },
                ignit_2d::Scene2DShape {
                    id: Some("b".into()),
                    shape: ignit_2d::Scene2DShapeKind::Rect,
                    size: [1.0, 1.0],
                    transform: ignit_2d::Scene2DTransform::from_translation([-9.0, 0.0]),
                    ..ignit_2d::Scene2DShape::default()
                },
            ],
            ..ignit_2d::Scene2D::default()
        };
        let id = shell.open_document(Box::new(Scene2DEditorDocument::new(scene)), None);
        assert!(shell.activate(id));
        shell.select_one("a");
        world.insert_resource(shell);
        let mut state = EditorAppState::default();
        sync_center(&mut world, &mut state);
        handle_toolbar(&mut world, &mut state, "editor_app_tool_rotate");
        assert_eq!(state.scene2d_view.tool, SceneTransformTool::Rotate);
        handle_menu_action(&mut world, &mut state, "scene.tool.scale");
        assert_eq!(state.scene2d_view.tool, SceneTransformTool::Scale);
        handle_menu_action(&mut world, &mut state, "scene.orientation.local");
        assert_eq!(state.scene2d_view.orientation, TransformOrientation::Local);
        handle_menu_action(&mut world, &mut state, "scene.orientation.view");
        assert_eq!(state.scene2d_view.orientation, TransformOrientation::Local);

        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Character('f')],
                ..Default::default()
            },
        );
        assert!((state.scene2d_view.eye[0] - 3.0).abs() < 1e-4);
        assert!((state.scene2d_view.eye[1] - 4.0).abs() < 1e-4);

        handle_shortcuts(
            &mut world,
            &mut state,
            &UiInputState {
                keys_pressed: vec![UiKey::Character('p')],
                ..Default::default()
            },
        );
        assert_eq!(state.scene2d_view.isolated.as_deref(), Some("a"));
        let document = world
            .get_resource::<EditorShell>()
            .unwrap()
            .active_document()
            .unwrap()
            .as_any()
            .downcast_ref::<Scene2DEditorDocument>()
            .unwrap()
            .clone();
        let camera = scene2d_active_camera(&world, &state.scene2d_view);
        assert!(
            pick_scene2d_shape(document.scene(), cgmath::Point2::new(3.0, 4.0), Some("a"))
                .is_some()
        );
        assert!(
            pick_scene2d_shape(document.scene(), cgmath::Point2::new(-9.0, 0.0), Some("a"))
                .is_none()
        );
        assert!(
            pick_scene2d_shape(document.scene(), cgmath::Point2::new(-9.0, 0.0), None).is_some()
        );
        let _ = camera;
    }

    #[test]
    fn composed_2d_layers_preview_and_select_the_owning_layer_row() {
        let directory = temp_editor_dir("composed-2d");
        let root_path = directory.join("root.ron");
        let child_path = directory.join("props.ron");
        let root = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("root".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                ..ignit_2d::Scene2DShape::default()
            }],
            ..ignit_2d::Scene2D::default()
        };
        let child = ignit_2d::Scene2D {
            shapes: vec![ignit_2d::Scene2DShape {
                id: Some("nested".into()),
                shape: ignit_2d::Scene2DShapeKind::Rect,
                size: [1.0, 1.0],
                transform: ignit_2d::Scene2DTransform::from_translation([3.0, 0.0]),
                ..ignit_2d::Scene2DShape::default()
            }],
            ..ignit_2d::Scene2D::default()
        };
        std::fs::write(
            &root_path,
            SceneDocument::scene_2d(root)
                .with_layer(ignit_scene_document::SceneLayer::new("props", "props.ron"))
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &child_path,
            SceneDocument::scene_2d(child).to_ron().unwrap(),
        )
        .unwrap();

        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        open_document_from_path(&mut world, &mut state, root_path.to_str().unwrap()).unwrap();
        sync_center(&mut world, &mut state);
        let composed = state.scene_layer_composed.as_ref().expect("composed scene");
        let scene = composed.scene_2d.as_ref().unwrap();
        let ids: Vec<&str> = scene
            .shapes
            .iter()
            .map(|shape| shape.id.as_deref().unwrap())
            .collect();
        assert_eq!(ids, vec!["root", "props::nested"]);
        assert_eq!(
            composed
                .source_for("props::nested")
                .unwrap()
                .layer_selection_id,
            "__scene_layer:props"
        );
        assert_eq!(state.scene2d_preview_entities.len(), 2);

        let viewport = viewport_rect(&world).unwrap();
        let (width, height) = scene2d_viewport_size(viewport);
        let camera = scene2d_active_camera(&world, &state.scene2d_view);
        let screen = camera.world_to_screen(cgmath::Point2::new(3.0, 0.0), width, height);
        let pointer = UiPoint::new(viewport.x + screen.x, viewport.y + screen.y);
        let input = UiInputState {
            pointer,
            primary_pressed: true,
            primary_down: true,
            ..Default::default()
        };
        handle_scene2d_input(&mut world, &mut state, &input);
        let shell = world.get_resource::<EditorShell>().unwrap();
        assert_eq!(shell.selection().primary(), Some("__scene_layer:props"));
        assert!(state.status.contains("Layer"), "{}", state.status);
        drop(shell);
        handle_menu_action(&mut world, &mut state, "scene.reload_layers");
        assert!(state.scene_layer_composed.is_none());
        sync_center(&mut world, &mut state);
        assert!(state.scene_layer_composed.is_some());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn composed_3d_layers_join_the_preview_and_reload_layers_resyncs() {
        let directory = temp_editor_dir("composed-3d");
        let root_path = directory.join("root.ron");
        let child_path = directory.join("props.ron");
        std::fs::write(
            &root_path,
            SceneDocument::scene_3d(starter_scene().scene().clone())
                .with_layer(ignit_scene_document::SceneLayer::new("props", "props.ron"))
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &child_path,
            SceneDocument::scene_3d(starter_scene().scene().clone())
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        open_document_from_path(&mut world, &mut state, root_path.to_str().unwrap()).unwrap();
        sync_center(&mut world, &mut state);
        let composed = state.scene_layer_composed.as_ref().expect("composed scene");
        let scene = composed.scene_3d.as_ref().unwrap();
        assert!(
            scene
                .entities
                .iter()
                .any(|entity| entity.id.as_deref() == Some("props::cube"))
        );
        assert!(composed.source_for("props::cube").is_some());
        let revision_before = state.scene_view.revision();
        assert_ne!(revision_before, 0);
        handle_menu_action(&mut world, &mut state, "scene.reload_layers");
        sync_center(&mut world, &mut state);
        assert!(state.scene_layer_composed.is_some());
        assert_ne!(state.scene_view.revision(), revision_before);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn dropping_a_ui_scene_on_a_scene_adds_a_resolved_layer_preview() {
        let directory = temp_editor_dir("scene-layer");
        let root_path = directory.join("scene.ron");
        std::fs::write(
            &root_path,
            SceneDocument::scene_3d(starter_scene().scene().clone())
                .to_ron()
                .unwrap(),
        )
        .unwrap();
        let layer_path = directory.join("hud.ron");
        let hud = UiDocument {
            version: ignit_ui::UI_DOCUMENT_VERSION,
            roots: vec![
                UiDocumentNode::new("hud")
                    .layout(UiLayout::column().size(320.0, 180.0))
                    .child(UiDocumentNode::new("title").text("HUD")),
            ],
        };
        std::fs::write(&layer_path, SceneDocument::ui(hud).to_ron().unwrap()).unwrap();

        let mut world = test_editor_world();
        world.insert_resource(EditorShell::new());
        let mut state = EditorAppState::default();
        open_document_from_path(&mut world, &mut state, root_path.to_str().unwrap())
            .expect("root scene opens");
        let drag = AssetDrag {
            path: "hud.ron".to_string(),
            kind: AssetKind::UiDocument,
            start: UiPoint::ZERO,
            active: true,
        };
        let target = DetectedDropTarget {
            kind: DropTargetKind::Viewport,
            channel_context: None,
        };
        perform_asset_drop(
            &mut world,
            &mut state,
            &drag,
            &target,
            UiPoint::new(400.0, 300.0),
        );
        assert!(
            state.status.contains("Added hud.ron as a scene layer"),
            "{}",
            state.status
        );
        let layers = {
            let shell = world.get_resource::<EditorShell>().unwrap();
            shell
                .active_document()
                .unwrap()
                .as_any()
                .downcast_ref::<SceneEditorDocument>()
                .unwrap()
                .layers()
                .to_vec()
        };
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].path, "hud.ron");
        assert_eq!(
            world
                .get_resource::<EditorShell>()
                .unwrap()
                .selection()
                .primary(),
            Some("__scene_layer:hud")
        );

        sync_center(&mut world, &mut state);
        assert_eq!(state.scene_layer_roots.len(), 1);
        {
            let forest = world.get_resource::<UiForest>().unwrap();
            assert!(
                forest
                    .find(&"editor_app_scene_layer_0__hud".into())
                    .is_some()
            );
            assert!(
                forest
                    .find(&"editor_app_scene_layer_0__title".into())
                    .is_some()
            );
            assert!(forest.find(&"hud".into()).is_none());
        }

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .set_property("layer.visible", ignit_editor::PropertyValue::Bool(false))
            .unwrap();
        sync_center(&mut world, &mut state);
        assert!(state.scene_layer_roots.is_empty());
        assert!(
            world
                .get_resource::<UiForest>()
                .unwrap()
                .find(&"editor_app_scene_layer_0__hud".into())
                .is_none()
        );

        world
            .get_resource_mut::<EditorShell>()
            .unwrap()
            .save_active()
            .unwrap();
        let saved = SceneDocument::load(&root_path).unwrap();
        assert_eq!(saved.layers.len(), 1);
        assert_eq!(saved.layers[0].path, "hud.ron");
        assert!(!saved.layers[0].visible);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn project_explorer_audio_cards_preview_replace_stop_and_clean_up() {
        use ignit_audio::AudioEvent;
        use ignit_ecs::Events;

        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(Events::<AudioEvent>::new());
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

        let mut state = EditorAppState {
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![
                "Audio/chime.wav".to_string(),
                "Audio/room.ogg".to_string(),
            ])),
            project_folder: "Audio".to_string(),
            preview_assets_loaded: true,
            ..Default::default()
        };
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let card_index = |state: &EditorAppState, path: &str| {
            state
                .project_grid
                .iter()
                .position(|item| item.path() == path)
                .unwrap_or_else(|| panic!("missing grid item {path}"))
        };
        let card_label = |world: &World, index: usize| {
            let id = format!("{PROJECT_EXPLORER_CARD_PREFIX}{index}_badge");
            let entity = ui_entity(world, &id).unwrap_or_else(|| panic!("missing {id}"));
            world
                .get_component_store::<UiText>()
                .and_then(|store| {
                    store
                        .get_component(entity.index)
                        .map(|text| text.value.clone())
                })
                .unwrap_or_default()
        };
        let drain_events = |world: &mut World| -> Vec<AudioEvent> {
            world
                .get_resource_mut::<Events<AudioEvent>>()
                .expect("audio events")
                .drain()
                .collect()
        };

        let room = card_index(&state, "Audio/room.ogg");
        let chime = card_index(&state, "Audio/chime.wav");
        assert_eq!(card_label(&world, room), "AUD · Play");

        // Clicking an audio card selects it and starts a looping UI-bus preview.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{room}"),
        );
        assert_eq!(state.project_selected.as_deref(), Some("Audio/room.ogg"));
        assert!(state.status.contains("Playing Audio/room.ogg"));
        let active = state
            .audio_preview
            .active()
            .cloned()
            .expect("active preview");
        assert_eq!(active.path, "Audio/room.ogg");
        let events = drain_events(&mut world);
        assert_eq!(events.len(), 1);
        match &events[0] {
            AudioEvent::Play(request) => {
                assert_eq!(request.clip.path(), "Audio/room.ogg");
                assert_eq!(request.entity, Some(active.entity));
                assert_eq!(request.bus, ignit_audio::AudioBusId::Ui);
                assert!(request.settings.looping);
                assert!(!request.settings.spatial);
            }
            other => panic!("expected play event, got {other:?}"),
        }
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(card_label(&world, room), "AUD · Stop");
        assert_eq!(card_label(&world, chime), "AUD · Play");

        // Clicking a different audio card replaces the preview cleanly.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{chime}"),
        );
        assert!(!state.audio_preview.is_playing("Audio/room.ogg"));
        let next = state.audio_preview.active().cloned().expect("new preview");
        assert_eq!(next.path, "Audio/chime.wav");
        assert_ne!(next.entity, active.entity);
        assert!(!world.entities().any(|entity| entity == active.entity));
        let events = drain_events(&mut world);
        assert_eq!(events.len(), 2);
        assert!(
            matches!(&events[0], AudioEvent::Stop(entity) if *entity == active.entity),
            "replacement stops the previous preview entity first: {events:?}"
        );
        assert!(
            matches!(&events[1], AudioEvent::Play(request)
                if request.entity == Some(next.entity)
                    && request.clip.path() == "Audio/chime.wav"),
            "replacement starts the new preview: {events:?}"
        );

        // Clicking the same card again stops the preview and releases its entity.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{chime}"),
        );
        assert!(state.audio_preview.active().is_none());
        assert!(
            state
                .status
                .contains("Stopped audio preview: Audio/chime.wav")
        );
        assert!(!world.entities().any(|entity| entity == next.entity));
        let events = drain_events(&mut world);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], AudioEvent::Stop(entity) if *entity == next.entity));
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert_eq!(card_label(&world, chime), "AUD · Play");

        // A preview stops when the card disappears from the current explorer view.
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{room}"),
        );
        drain_events(&mut world);
        let vanished = state
            .audio_preview
            .active()
            .cloned()
            .expect("active preview");
        state.project_filter = "no-such-asset".to_string();
        rebuild_project_explorer(&mut world, &mut state);
        assert!(state.audio_preview.active().is_none());
        assert!(state.status.contains("no longer visible"));
        assert!(!world.entities().any(|entity| entity == vanished.entity));
        let events = drain_events(&mut world);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], AudioEvent::Stop(entity) if *entity == vanished.entity));

        // Hiding the editor stops any active preview.
        state.project_filter.clear();
        rebuild_project_explorer(&mut world, &mut state);
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}{room}"),
        );
        drain_events(&mut world);
        let hidden = state
            .audio_preview
            .active()
            .cloned()
            .expect("active preview");
        set_editor_visible(&mut world, &mut state, false);
        assert!(!state.visible);
        assert!(state.audio_preview.active().is_none());
        assert!(!world.entities().any(|entity| entity == hidden.entity));
        let events = drain_events(&mut world);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], AudioEvent::Stop(entity) if *entity == hidden.entity));
    }

    #[test]
    fn audio_preview_without_audio_module_is_a_safe_no_op() {
        let mut world = World::new();
        let mut state = EditorAppState::default();
        toggle_audio_preview(&mut world, &mut state, "Audio/room.ogg");
        assert!(state.audio_preview.active().is_none());
        assert!(state.status.contains("unavailable"));
        assert!(
            world
                .get_resource::<ignit_ecs::Events<ignit_audio::AudioEvent>>()
                .is_none()
        );
    }

    #[test]
    fn project_explorer_audio_card_shows_ready_waveform_and_cleans_inspection() {
        use ignit_audio::{
            AudioAnalysisConfig, AudioAnalysisState, AudioClipHandle, AudioEvent, AudioInspection,
            analyze_samples,
        };
        use ignit_ecs::Events;

        let mut world = World::new();
        ignit_ui::init(&mut world);
        world.insert_resource(Events::<AudioEvent>::new());
        world.insert_resource(AudioInspection::new());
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

        let mut state = EditorAppState {
            project_assets: Arc::new(ProjectAssetIndex::from_paths(vec![
                "Audio/room.ogg".to_string(),
            ])),
            project_folder: "Audio".to_string(),
            preview_assets_loaded: true,
            ..Default::default()
        };
        rebuild_project_explorer(&mut world, &mut state);
        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}0"),
        );
        assert_eq!(
            world
                .get_resource::<AudioInspection>()
                .unwrap()
                .preview()
                .map(AudioClipHandle::path),
            Some("Audio/room.ogg")
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let waveform_id = format!("{PROJECT_EXPLORER_CARD_PREFIX}0_waveform");
        assert!(
            ui_entity(&world, &waveform_id).is_none(),
            "the strip appears only after analysis is ready"
        );

        let analysis = analyze_samples(
            &[0.25, -0.5, 0.0, 0.75],
            8_000,
            AudioAnalysisConfig::default(),
        );
        world
            .get_resource_mut::<AudioInspection>()
            .unwrap()
            .set_clip_state(
                AudioClipHandle::new("Audio/room.ogg"),
                AudioAnalysisState::Ready(Arc::new(analysis)),
            );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        let waveform = ui_entity(&world, &waveform_id).expect("waveform strip");
        let widget = world
            .get_component_store::<ignit_ui::UiWidget>()
            .and_then(|store| store.get_component(waveform.index).cloned())
            .expect("waveform widget");
        match widget.spec {
            ignit_ui::UiWidgetSpec::Waveform {
                minimums,
                maximums,
                range,
            } => {
                assert_eq!(minimums, vec![0.25, -0.5, 0.0, 0.75]);
                assert_eq!(maximums, vec![0.25, -0.5, 0.0, 0.75]);
                assert!((range - 0.75).abs() < 1.0e-6);
            }
            other => panic!("expected waveform spec, got {other:?}"),
        }

        handle_toolbar(
            &mut world,
            &mut state,
            &format!("{PROJECT_EXPLORER_CARD_PREFIX}0"),
        );
        assert!(
            world
                .get_resource::<AudioInspection>()
                .unwrap()
                .preview()
                .is_none()
        );
        rebuild_project_explorer(&mut world, &mut state);
        ignit_ui::update(&mut world, &mut text);
        assert!(ui_entity(&world, &waveform_id).is_none());
    }
}

#[cfg(test)]
mod editor_mode_tests {
    use super::editor_mode_flag;

    #[test]
    fn editor_mode_env_is_truthy_unless_disabled() {
        assert!(editor_mode_flag(Some("1")));
        assert!(editor_mode_flag(Some("true")));
        assert!(editor_mode_flag(Some("yes")));
        assert!(!editor_mode_flag(None));
        assert!(!editor_mode_flag(Some("0")));
        assert!(!editor_mode_flag(Some("false")));
        assert!(!editor_mode_flag(Some("  ")));
    }
}

#[cfg(test)]
mod project_explorer_layout_tests {
    use super::*;

    #[test]
    fn project_explorer_reopens_bottom_from_the_view_menu() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::viewport());
        world.insert_resource(dock);
        let mut state = EditorAppState::default();

        show_project_explorer(&mut world, &mut state);

        let dock = world.get_resource::<UiDockState>().unwrap();
        let id = UiId::from(PROJECT_EXPLORER);
        assert!(dock.layout.contains(&id));
        let regions = dock.layout.regions(UiRect::new(
            0.0,
            TOPBAR_HEIGHT,
            1440.0,
            900.0 - TOPBAR_HEIGHT,
        ));
        let explorer = regions
            .leaves
            .iter()
            .find(|leaf| leaf.tabs.contains(&id))
            .expect("project explorer leaf");
        assert!(
            explorer.rect.y >= TOPBAR_HEIGHT + 400.0,
            "Project Explorer should reopen at the bottom: {explorer:?}"
        );
    }

    #[test]
    fn editor_top_bar_stays_available_without_project_explorer() {
        let mut world = World::new();
        ignit_ui::init(&mut world);
        let mut dock = UiDockState::default();
        dock.enabled = true;
        dock.layout = UiDockLayout::new(UiDockNode::tabs([OUTLINER]));
        dock.host = Some(ROOT.into());
        dock.top_inset = TOPBAR_HEIGHT;
        world.insert_resource(dock);
        let root = build_root(1440.0, 900.0);
        UiBuilder::new().root(root).build(&mut world).unwrap();
        close_orphaned_windows(&mut world, false);

        let topbar = ui_entity(&world, TOPBAR).unwrap();
        let menu_bar = ui_entity(&world, MENU_BAR).unwrap();
        assert!(ui_ancestor_or_self(&world, topbar, menu_bar));
        let project_explorer = ui_entity(&world, PROJECT_EXPLORER).unwrap();
        let search = ui_entity(&world, PROJECT_EXPLORER_SEARCH).unwrap();
        assert!(ui_ancestor_or_self(&world, project_explorer, search));
        let explorer_style = world
            .get_component_store::<UiStyle>()
            .and_then(|store| store.get_component(project_explorer.index).cloned())
            .unwrap();
        assert_eq!(
            explorer_style.visible,
            Some(false),
            "the omitted Project Explorer stays hidden while the global top bar remains"
        );
    }
}
