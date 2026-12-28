//! Desktop project launcher screen authored in a RON UI document.
//!
//! The launcher is an Ignit app: its layout, labels, form fields, and buttons
//! live in [`LAUNCHER_UI_RON`], spawned through the retained UI document path.
//! This module only binds the stable UI node IDs to launcher state:
//!
//! - recent-project persistence in a per-user RON file,
//! - folder validation and launching a project in editor mode
//!   (`ignit run --editor`),
//! - creating a new project by spawning `ignit init --yes`,
//! - opening the bundled unified RON example scene directly in the editor.
//!
//! Opened projects run in their own process with the project root as working
//! directory so asset loading, layout persistence, and relative paths match a
//! normal `ignit run`. The bundled example is materialized from embedded RON
//! files and opened by re-launching the current executable with
//! [`EDITOR_OPEN_ENV`], which the standalone editor demo handles by starting
//! [`crate::EditorAppModule`] with that document.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use cgmath::{Point3, Rad};
use ignit_app::{Module, UiSystem};
use ignit_ecs::World;
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, EngineEvent, EngineEvents, EnvironmentDescriptorResource,
    Position, Rotation,
};
use ignit_serialization::DocumentFormat;
use ignit_ui::{
    UiDocument, UiEvent, UiForest, UiHandle, UiId, UiTheme, UiThemes, UiWidget, UiWidgetSpec,
};
use ignit_world_environment::WorldEnvironmentDescriptor;
use serde::{Deserialize, Serialize};

/// Environment variable that opens a document directly in editor mode.
///
/// The bundled launcher example uses this when re-launching the editor
/// executable with the materialized example directory as its working
/// directory.
pub const EDITOR_OPEN_ENV: &str = "IGNIT_EDITOR_OPEN";

pub use crate::module::EDITOR_MODE_ENV;

/// Embedded launcher screen authored as a versioned RON UI document.
pub const LAUNCHER_UI_RON: &str = include_str!("launcher_ui.ron");

/// Embedded unified RON scene used by the bundled editor example.
pub const BUNDLED_EXAMPLE_SCENE_RON: &str = include_str!("launcher_example_scene.ron");

/// Embedded UI layer referenced by the bundled example scene.
pub const BUNDLED_EXAMPLE_UI_RON: &str = include_str!("launcher_example_ui.ron");

const UI_DOCUMENT_NAME: &str = "editor_launcher";
const RECENT_ROW_COUNT: usize = 6;
const RECENT_LIMIT: usize = 12;
const PROJECT_TEMPLATES: [&str; 3] = ["minimal-3d", "all-in-one", "minimal-2d"];

const OPEN_PATH_FIELD: &str = "launcher_open_path";
const OPEN_BUTTON: &str = "launcher_open_button";
const OPEN_EXAMPLE_BUTTON: &str = "launcher_open_example";
const NEW_NAME_FIELD: &str = "launcher_new_name";
const NEW_PARENT_FIELD: &str = "launcher_new_parent";
const NEW_TEMPLATE_DROPDOWN: &str = "launcher_new_template";
const NEW_GIT_BUTTON: &str = "launcher_new_git";
const NEW_CREATE_BUTTON: &str = "launcher_new_create";
const RECENT_EMPTY_LABEL: &str = "launcher_recent_empty";
const STATUS_LABEL: &str = "launcher_status";
const NEW_GIT_LABEL: &str = "launcher_new_git";

/// One text file materialized for a bundled launcher example.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LauncherExampleFile {
    /// Path relative to the example root, for example `Assets/Scenes/example.ron`.
    pub path: String,
    /// File contents.
    pub source: String,
}

/// Bundled example project served by the launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LauncherExample {
    /// Display name shown by the launcher.
    pub title: String,
    /// Entry scene path relative to the materialized example root.
    pub entry: String,
    /// Files written into the example root before opening it.
    pub files: Vec<LauncherExampleFile>,
}

impl LauncherExample {
    /// Returns the engine-authored example bundle (a unified 3D scene with a
    /// layered RON UI document).
    pub fn bundled() -> Self {
        Self {
            title: "Bundled Example".to_string(),
            entry: "Assets/Scenes/launcher_example.ron".to_string(),
            files: vec![
                LauncherExampleFile {
                    path: "Assets/Scenes/launcher_example.ron".to_string(),
                    source: BUNDLED_EXAMPLE_SCENE_RON.to_string(),
                },
                LauncherExampleFile {
                    path: "Assets/Scenes/launcher_example_ui.ron".to_string(),
                    source: BUNDLED_EXAMPLE_UI_RON.to_string(),
                },
            ],
        }
    }
}

/// Configuration for [`EditorLauncherModule`].
#[derive(Clone, Debug)]
pub struct EditorLauncherSettings {
    /// Overrides the recent-projects RON store path.
    ///
    /// Defaults to `<config dir>/Ignit/editor_projects.ron`.
    pub recent_store_path: Option<PathBuf>,
    /// Overrides the RON launcher UI document source.
    pub ui_source: Option<String>,
    /// Bundled example served by the launcher; `None` hides the example action.
    pub example: Option<LauncherExample>,
}

impl Default for EditorLauncherSettings {
    fn default() -> Self {
        Self {
            recent_store_path: None,
            ui_source: None,
            example: Some(LauncherExample::bundled()),
        }
    }
}

/// Module hosting the desktop project launcher.
pub struct EditorLauncherModule {
    settings: EditorLauncherSettings,
}

impl EditorLauncherModule {
    /// Creates the launcher module with the given settings.
    pub fn new(settings: EditorLauncherSettings) -> Self {
        Self { settings }
    }
}

impl Default for EditorLauncherModule {
    fn default() -> Self {
        Self::new(EditorLauncherSettings::default())
    }
}

impl Module for EditorLauncherModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
    ) -> Vec<Box<dyn ignit_ecs::System>> {
        ignit_ui::init(ecs);
        install_themes(ecs);
        ensure_launcher_camera(ecs);

        let source = self
            .settings
            .ui_source
            .clone()
            .unwrap_or_else(|| LAUNCHER_UI_RON.to_string());
        match UiDocument::from_source(&source, DocumentFormat::Ron) {
            Ok(document) => {
                if let Err(error) = ignit_ui::spawn_document(ecs, &document, Some(UI_DOCUMENT_NAME))
                {
                    log::error!("Launcher UI document failed to spawn: {error}");
                }
            }
            Err(error) => {
                log::error!("Launcher UI document failed to parse: {error}");
            }
        }

        let mut state = LauncherState::new(&self.settings);
        if let Err(error) = state.ensure_loaded() {
            state.status = error;
        }
        sync_launcher_ui(ecs, &mut state);
        Vec::new()
    }

    fn ui_systems(&self, _ecs: &mut World) -> Vec<Box<dyn UiSystem>> {
        vec![Box::new(EditorLauncherSystem {
            settings: self.settings.clone(),
            state: LauncherState::new(&self.settings),
        })]
    }
}

fn install_themes(ecs: &mut World) {
    if let Some(mut themes) = ecs.get_resource_mut::<UiThemes>() {
        themes
            .named
            .entry("dark".to_string())
            .or_insert_with(UiTheme::dark);
        themes
            .named
            .entry("light".to_string())
            .or_insert_with(UiTheme::light);
    }
}

fn ensure_launcher_camera(ecs: &mut World) {
    if ecs.get_resource::<ActiveCamera>().is_none() {
        let camera = ecs.spawn_entity();
        let _ = ecs.attach_component(
            &camera,
            CameraDescriptor {
                label: "Launcher camera".into(),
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
    }
    ecs.insert_resource(EnvironmentDescriptorResource(Some(
        WorldEnvironmentDescriptor::None,
    )));
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct RecentProjectsFile {
    #[serde(default)]
    projects: Vec<RecentProject>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct RecentProject {
    path: String,
    name: String,
    #[serde(default)]
    last_opened: u64,
}

impl RecentProjectsFile {
    fn load(path: &Path) -> Result<Self, String> {
        let source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
        };
        DocumentFormat::Ron.parse(&source)
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let source = DocumentFormat::Ron.serialize(self)?;
        ignit_editor::atomic_write(path, &source).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProjectInfo {
    root: PathBuf,
    name: String,
}

#[derive(Clone, Debug)]
enum PendingKind {
    CreateProject { root: PathBuf, name: String },
}

struct PendingTask {
    child: Child,
    kind: PendingKind,
    label: String,
}

struct LauncherState {
    recent_store_path: PathBuf,
    recent: Vec<RecentProject>,
    has_example: bool,
    template_index: usize,
    init_git: bool,
    status: String,
    pending: Option<PendingTask>,
    signature: String,
    loaded: bool,
}

impl LauncherState {
    fn new(settings: &EditorLauncherSettings) -> Self {
        Self {
            recent_store_path: settings
                .recent_store_path
                .clone()
                .unwrap_or_else(default_recent_store_path),
            recent: Vec::new(),
            has_example: settings.example.is_some(),
            template_index: 0,
            init_git: true,
            status: "Ready".to_string(),
            pending: None,
            signature: String::new(),
            loaded: false,
        }
    }

    fn ensure_loaded(&mut self) -> Result<(), String> {
        if self.loaded {
            return Ok(());
        }
        self.loaded = true;
        self.recent = RecentProjectsFile::load(&self.recent_store_path)?.projects;
        Ok(())
    }

    fn save_recent(&mut self) {
        let file = RecentProjectsFile {
            projects: self.recent.clone(),
        };
        if let Err(error) = file.save(&self.recent_store_path) {
            log::warn!("Could not save recent projects: {error}");
        }
    }

    fn add_recent(&mut self, info: &ProjectInfo) {
        let path = info.root.display().to_string();
        self.recent.retain(|entry| entry.path != path);
        self.recent.insert(
            0,
            RecentProject {
                path,
                name: info.name.clone(),
                last_opened: unix_seconds(),
            },
        );
        self.recent.truncate(RECENT_LIMIT);
        self.save_recent();
    }

    fn remove_recent(&mut self, index: usize) {
        if index < self.recent.len() {
            self.recent.remove(index);
            self.save_recent();
        }
    }
}

fn default_recent_store_path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ignit")
        .join("editor_projects.ron")
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn resolve_user_path(text: &str) -> Result<PathBuf, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return std::env::current_dir().map_err(|error| error.to_string());
    }
    let expanded = if trimmed == "~" {
        dirs::home_dir().ok_or_else(|| "Home directory is unavailable".to_string())?
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        dirs::home_dir()
            .ok_or_else(|| "Home directory is unavailable".to_string())?
            .join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if expanded.is_absolute() {
        Ok(expanded)
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .map_err(|error| error.to_string())
    }
}

fn validate_project_root(path: &Path) -> Result<ProjectInfo, String> {
    let root = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(path)
    };
    let root = fs::canonicalize(&root).unwrap_or(root);
    if !root.is_dir() {
        return Err(format!("Project folder not found: {}", root.display()));
    }
    if !root.join("Ignit.toml").is_file() {
        return Err(format!(
            "Not an Ignit project (missing Ignit.toml): {}",
            root.display()
        ));
    }
    if !root.join("Cargo.toml").is_file() {
        return Err(format!(
            "Not a runnable Ignit project (missing Cargo.toml): {}",
            root.display()
        ));
    }
    let name = project_name(&root);
    Ok(ProjectInfo { root, name })
}

fn project_name(root: &Path) -> String {
    if let Ok(cargo) = fs::read_to_string(root.join("Cargo.toml"))
        && let Some(name) = cargo_package_name(&cargo)
    {
        return name;
    }
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Ignit Project".to_string())
}

fn cargo_package_name(source: &str) -> Option<String> {
    let mut in_package = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed == "[package]" {
            in_package = true;
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_package = false;
            continue;
        }
        if in_package
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "name"
        {
            let name = value.trim().trim_matches('"').trim_matches('\'');
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn resolve_ignit_cli() -> PathBuf {
    if let Ok(path) = std::env::var("IGNIT_CLI") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        for name in ["ignit", "ignit.exe"] {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("ignit")
}

fn open_project_command(cli: &Path, root: &Path) -> Command {
    let mut command = Command::new(cli);
    command
        .arg("run")
        .arg("--editor")
        .current_dir(root)
        .env(EDITOR_MODE_ENV, "1");
    command
}

fn init_project_command(
    cli: &Path,
    name: &str,
    parent: &Path,
    template: &str,
    init_git: bool,
    current_dir: &Path,
) -> Command {
    let mut command = Command::new(cli);
    command
        .arg("init")
        .arg(name)
        .arg("--yes")
        .arg("--parent-path")
        .arg(parent)
        .arg("--template")
        .arg(template)
        .current_dir(current_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if !init_git {
        command.arg("--no-git");
    }
    command
}

fn spawn_open_project(root: &Path) -> Result<Child, String> {
    let cli = resolve_ignit_cli();
    open_project_command(&cli, root).spawn().map_err(|error| {
        format!(
            "Could not run {} in {}: {error}",
            cli.display(),
            root.display()
        )
    })
}

fn materialize_example(example: &LauncherExample) -> Result<PathBuf, String> {
    let root = dirs::data_dir()
        .or_else(dirs::config_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("Ignit")
        .join("EditorExample");
    materialize_example_into(example, &root)?;
    Ok(root)
}

fn materialize_example_into(example: &LauncherExample, root: &Path) -> Result<(), String> {
    for file in &example.files {
        let path = root.join(&file.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        fs::write(&path, &file.source)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    }
    Ok(())
}

fn spawn_open_example(example: &LauncherExample) -> Result<Child, String> {
    let root = materialize_example(example)?;
    let executable = std::env::current_exe()
        .map_err(|error| format!("Could not locate the editor executable: {error}"))?;
    Command::new(executable)
        .current_dir(&root)
        .env(EDITOR_MODE_ENV, "1")
        .env(EDITOR_OPEN_ENV, &example.entry)
        .spawn()
        .map_err(|error| format!("Could not open the bundled example: {error}"))
}

fn request_close(world: &mut World) {
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.push(EngineEvent::RequestClose);
    }
}

struct EditorLauncherSystem {
    settings: EditorLauncherSettings,
    state: LauncherState,
}

impl UiSystem for EditorLauncherSystem {
    fn name(&self) -> &str {
        "ignit-editor-launcher"
    }

    fn run(&mut self, world: &mut World) {
        if let Err(error) = self.state.ensure_loaded() {
            self.state.status = error;
        }
        self.poll_pending(world);

        let events: Vec<UiEvent> = world
            .get_resource::<ignit_ecs::Events<UiEvent>>()
            .map(|events| events.read().cloned().collect())
            .unwrap_or_default();
        for event in events {
            self.handle_event(world, event);
        }
        sync_launcher_ui(world, &mut self.state);
    }
}

impl EditorLauncherSystem {
    fn poll_pending(&mut self, world: &mut World) {
        let Some(task) = self.state.pending.as_mut() else {
            return;
        };
        let finished = match task.child.try_wait() {
            Ok(Some(status)) => Some((
                status,
                task.child.stderr.take(),
                task.kind.clone(),
                task.label.clone(),
            )),
            Ok(None) => None,
            Err(error) => {
                let label = task.label.clone();
                log::warn!("Launcher background task failed to report status: {error}");
                self.state.pending = None;
                self.state.status = format!("{label} failed: {error}");
                return;
            }
        };
        let Some((status, stderr, kind, label)) = finished else {
            return;
        };
        self.state.pending = None;
        let mut error_output = String::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_string(&mut error_output);
        }
        if !status.success() {
            let detail = error_output.trim();
            self.state.status = if detail.is_empty() {
                format!("{label} failed with {status}")
            } else {
                format!(
                    "{label} failed: {}",
                    detail.lines().last().unwrap_or(detail)
                )
            };
            return;
        }
        match kind {
            PendingKind::CreateProject { root, name } => match validate_project_root(&root) {
                Ok(info) => {
                    self.state.add_recent(&info);
                    self.state.status = format!("Created {name}; opening in editor mode...");
                    if let Err(error) = spawn_open_project(&info.root) {
                        self.state.status = error;
                    } else {
                        request_close(world);
                    }
                }
                Err(error) => {
                    self.state.status = format!("Created {name}, but {error}");
                }
            },
        }
    }

    fn handle_event(&mut self, world: &mut World, event: UiEvent) {
        match event {
            UiEvent::Click { id, .. } => self.handle_click(world, id.as_str()),
            UiEvent::ValueChanged { id, value, .. } if id.as_str() == NEW_TEMPLATE_DROPDOWN => {
                if let Ok(index) = value.parse::<usize>()
                    && index < PROJECT_TEMPLATES.len()
                {
                    self.state.template_index = index;
                }
            }
            _ => {}
        }
    }

    fn handle_click(&mut self, world: &mut World, id: &str) {
        if id == OPEN_BUTTON {
            let path_text = text_field_value(world, OPEN_PATH_FIELD);
            match resolve_user_path(&path_text).and_then(|path| validate_project_root(&path)) {
                Ok(info) => {
                    self.state.add_recent(&info);
                    self.open_project(world, &info);
                }
                Err(error) => self.state.status = error,
            }
            return;
        }
        if id == OPEN_EXAMPLE_BUTTON {
            let Some(example) = self.settings.example.clone() else {
                self.state.status = "No bundled example is configured".to_string();
                return;
            };
            match spawn_open_example(&example) {
                Ok(_) => {
                    self.state.status = format!("Opening {}...", example.title);
                    request_close(world);
                }
                Err(error) => self.state.status = error,
            }
            return;
        }
        if id == NEW_GIT_BUTTON {
            self.state.init_git = !self.state.init_git;
            return;
        }
        if id == NEW_CREATE_BUTTON {
            self.create_project(world);
            return;
        }
        if let Some(index) = recent_index(id, "launcher_recent_open_") {
            let Some(entry) = self.state.recent.get(index).cloned() else {
                return;
            };
            match validate_project_root(Path::new(&entry.path)) {
                Ok(info) => {
                    self.state.add_recent(&info);
                    self.open_project(world, &info);
                }
                Err(error) => self.state.status = error,
            }
            return;
        }
        if let Some(index) = recent_index(id, "launcher_recent_remove_") {
            self.state.remove_recent(index);
        }
    }

    fn open_project(&mut self, world: &mut World, info: &ProjectInfo) {
        match spawn_open_project(&info.root) {
            Ok(_) => {
                self.state.status = format!("Opening {} in editor mode...", info.name);
                request_close(world);
            }
            Err(error) => self.state.status = error,
        }
    }

    fn create_project(&mut self, world: &mut World) {
        if self.state.pending.is_some() {
            self.state.status = "A project is already being created...".to_string();
            return;
        }
        let name = text_field_value(world, NEW_NAME_FIELD).trim().to_string();
        if name.is_empty() {
            self.state.status = "Enter a project name".to_string();
            return;
        }
        if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
            self.state.status = "Project name must not contain path separators".to_string();
            return;
        }
        let parent_text = text_field_value(world, NEW_PARENT_FIELD);
        let parent = match resolve_user_path(&parent_text) {
            Ok(parent) => parent,
            Err(error) => {
                self.state.status = error;
                return;
            }
        };
        let root = parent.join(&name);
        if root.exists() {
            self.state.status = format!("Destination already exists: {}", root.display());
            return;
        }
        let template = PROJECT_TEMPLATES
            .get(self.state.template_index)
            .copied()
            .unwrap_or(PROJECT_TEMPLATES[0]);
        let current_dir = std::env::current_dir().unwrap_or_else(|_| parent.clone());
        let cli = resolve_ignit_cli();
        let mut command = init_project_command(
            &cli,
            &name,
            &parent,
            template,
            self.state.init_git,
            &current_dir,
        );
        match command.spawn() {
            Ok(child) => {
                self.state.status = format!("Creating '{name}' with template '{template}'...");
                self.state.pending = Some(PendingTask {
                    child,
                    kind: PendingKind::CreateProject { root, name },
                    label: "ignit init".to_string(),
                });
            }
            Err(error) => {
                self.state.status = format!("Could not run {}: {error}", cli.display());
            }
        }
    }
}

fn recent_index(id: &str, prefix: &str) -> Option<usize> {
    id.strip_prefix(prefix)?.parse().ok()
}

fn text_field_value(world: &World, id: &str) -> String {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return String::new();
    };
    world
        .get_component_store::<UiWidget>()
        .and_then(|store| {
            store
                .get_component(handle.entity.index)
                .and_then(|widget| match &widget.spec {
                    UiWidgetSpec::TextBox { value, .. } => Some(value.clone()),
                    _ => None,
                })
        })
        .unwrap_or_default()
}

fn set_label(world: &mut World, id: &str, text: impl Into<String>) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(id)) {
        handle.set_text(world, text);
    }
}

fn set_visible(world: &mut World, id: &str, visible: bool) {
    if let Some(handle) = UiHandle::find(world, &UiId::from(id)) {
        handle.set_visible(world, visible);
    }
}

fn sync_launcher_ui(world: &mut World, state: &mut LauncherState) {
    if world.get_resource::<UiForest>().is_none() {
        return;
    }
    let mut signature = format!(
        "{}|{}|{}|{}",
        state.status,
        state.template_index,
        state.init_git,
        state.recent.len()
    );
    for entry in &state.recent {
        signature.push('|');
        signature.push_str(&entry.path);
    }
    if signature == state.signature {
        return;
    }
    state.signature = signature;

    set_label(world, STATUS_LABEL, state.status.clone());
    set_label(
        world,
        NEW_GIT_LABEL,
        if state.init_git {
            "Initialize Git: Yes"
        } else {
            "Initialize Git: No"
        },
    );
    set_visible(world, OPEN_EXAMPLE_BUTTON, state.has_example);
    set_visible(world, RECENT_EMPTY_LABEL, state.recent.is_empty());

    for index in 0..RECENT_ROW_COUNT {
        let row_id = format!("launcher_recent_row_{index}");
        let visible = index < state.recent.len();
        set_visible(world, &row_id, visible);
        if let Some(entry) = state.recent.get(index) {
            let missing = validate_project_root(Path::new(&entry.path)).is_err();
            let label = if missing {
                format!("{} — {} (missing)", entry.name, entry.path)
            } else {
                format!("{} — {}", entry.name, entry.path)
            };
            set_label(world, &format!("launcher_recent_label_{index}"), label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "ignit-launcher-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn make_project(root: &Path, package: &str) {
        fs::create_dir_all(root).unwrap();
        fs::write(root.join("Ignit.toml"), "[ignit]\n").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\n"),
        )
        .unwrap();
    }

    #[test]
    fn launcher_ui_ron_spawns_document_nodes() {
        let document = UiDocument::from_source(LAUNCHER_UI_RON, DocumentFormat::Ron)
            .expect("launcher UI RON parses");
        assert_eq!(document.reference_size().width, 1200.0);
        let mut world = World::new();
        ignit_ui::init(&mut world);
        ignit_ui::spawn_document(&mut world, &document, Some(UI_DOCUMENT_NAME))
            .expect("launcher UI spawns");
        for id in [
            "launcher_screen",
            OPEN_PATH_FIELD,
            OPEN_BUTTON,
            OPEN_EXAMPLE_BUTTON,
            NEW_NAME_FIELD,
            NEW_PARENT_FIELD,
            NEW_TEMPLATE_DROPDOWN,
            NEW_GIT_BUTTON,
            NEW_CREATE_BUTTON,
            STATUS_LABEL,
        ] {
            assert!(
                UiHandle::find(&world, &UiId::from(id)).is_some(),
                "missing launcher node {id}"
            );
        }
    }

    #[test]
    fn bundled_example_files_parse_as_unified_documents() {
        let example = LauncherExample::bundled();
        assert_eq!(example.files.len(), 2);
        let scene = ignit_scene_document::SceneDocument::from_source(
            BUNDLED_EXAMPLE_SCENE_RON,
            DocumentFormat::Ron,
        )
        .expect("example scene parses");
        assert_eq!(scene.kind(), ignit_scene_document::SceneKind::Scene3D);
        assert_eq!(scene.layers.len(), 1);
        assert_eq!(scene.layers[0].path, "Scenes/launcher_example_ui.ron");
        let ui = ignit_scene_document::SceneDocument::from_source(
            BUNDLED_EXAMPLE_UI_RON,
            DocumentFormat::Ron,
        )
        .expect("example UI layer parses");
        assert_eq!(ui.kind(), ignit_scene_document::SceneKind::Ui);
        assert!(ui.as_ui().is_some());
    }

    #[test]
    fn recent_projects_round_trip_and_deduplicate() {
        let directory = temp_dir("recent");
        let store = directory.join("editor_projects.ron");
        let settings = EditorLauncherSettings {
            recent_store_path: Some(store.clone()),
            example: None,
            ..Default::default()
        };
        let mut state = LauncherState::new(&settings);
        state.ensure_loaded().unwrap();
        let project_a = directory.join("a");
        let project_b = directory.join("b");
        make_project(&project_a, "alpha");
        make_project(&project_b, "beta");

        let info_a = validate_project_root(&project_a).unwrap();
        let info_b = validate_project_root(&project_b).unwrap();
        assert_eq!(info_a.name, "alpha");
        state.add_recent(&info_a);
        state.add_recent(&info_b);
        state.add_recent(&info_a);
        assert_eq!(state.recent.len(), 2);
        assert_eq!(state.recent[0].name, "alpha");
        assert_eq!(state.recent[1].name, "beta");

        let loaded = LauncherState::new(&settings);
        let mut loaded = loaded;
        loaded.ensure_loaded().unwrap();
        assert_eq!(loaded.recent.len(), 2);
        assert_eq!(loaded.recent[0].path, info_a.root.display().to_string());

        loaded.remove_recent(0);
        assert_eq!(loaded.recent.len(), 1);
        assert_eq!(loaded.recent[0].name, "beta");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn validation_rejects_non_projects() {
        let directory = temp_dir("validate");
        assert!(validate_project_root(&directory).is_err());
        make_project(&directory.join("demo"), "demo");
        let info = validate_project_root(&directory.join("demo")).unwrap();
        assert_eq!(info.name, "demo");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn open_project_uses_editor_mode_and_project_root() {
        let root = PathBuf::from("/tmp/example-project");
        let command = open_project_command(Path::new("ignit"), &root);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["run", "--editor"]);
        assert_eq!(command.get_current_dir(), Some(root.as_path()));
        let editor = command
            .get_envs()
            .find(|(key, _)| key.to_string_lossy() == EDITOR_MODE_ENV)
            .and_then(|(_, value)| value);
        assert_eq!(editor, Some(std::ffi::OsStr::new("1")));
    }

    #[test]
    fn init_project_command_maps_form_fields() {
        let parent = PathBuf::from("/tmp/projects");
        let cwd = PathBuf::from("/tmp/current");
        let command = init_project_command(
            Path::new("ignit"),
            "my-game",
            &parent,
            "minimal-3d",
            false,
            &cwd,
        );
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "init",
                "my-game",
                "--yes",
                "--parent-path",
                "/tmp/projects",
                "--template",
                "minimal-3d",
                "--no-git"
            ]
        );
        assert_eq!(command.get_current_dir(), Some(cwd.as_path()));
    }

    #[test]
    fn recent_index_parses_button_ids() {
        assert_eq!(
            recent_index("launcher_recent_open_2", "launcher_recent_open_"),
            Some(2)
        );
        assert_eq!(
            recent_index("launcher_recent_open_x", "launcher_recent_open_"),
            None
        );
        assert_eq!(
            recent_index("launcher_status", "launcher_recent_remove_"),
            None
        );
    }

    #[test]
    fn materialized_example_writes_all_files() {
        let example = LauncherExample::bundled();
        let directory = temp_dir("example");
        materialize_example_into(&example, &directory).unwrap();
        for file in &example.files {
            let path = directory.join(&file.path);
            assert_eq!(fs::read_to_string(&path).unwrap(), file.source);
        }
        let _ = fs::remove_dir_all(directory);
    }
}
