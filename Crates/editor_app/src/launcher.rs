//! Desktop project launcher screen authored in a RON UI document.
//!
//! The launcher is an Ignit app: its layout, labels, form fields, dialogs, and
//! buttons live in [`LAUNCHER_UI_RON`], spawned through the retained UI
//! document path. This module only binds the stable UI node IDs to launcher
//! state:
//!
//! - recent-project persistence in a per-user RON file (including pinning),
//! - search over the project list,
//! - folder validation and launching a project in editor mode
//!   (`ignit run --editor`),
//! - adding an existing project from a custom location,
//! - creating a new project by spawning `ignit init --yes` in the background.
//!
//! Opened projects run in their own process with the project root as working
//! directory so asset loading, layout persistence, and relative paths match a
//! normal `ignit run`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cgmath::{Point3, Rad};
use ignit_app::{Module, UiSystem};
use ignit_ecs::World;
use ignit_ecs_bridge::{
    ActiveCamera, CameraDescriptor, EngineEvent, EngineEvents, EnvironmentDescriptorResource,
    Position, Rotation,
};
use ignit_serialization::DocumentFormat;
use ignit_ui::{
    UiColor, UiDirty, UiDocument, UiEvent, UiForest, UiFrameInput, UiHandle, UiId, UiKey, UiStyle,
    UiText, UiTheme, UiThemes, UiWidget, UiWidgetSpec,
};
use ignit_world_environment::WorldEnvironmentDescriptor;
use serde::{Deserialize, Serialize};

/// Environment variable that opens a document directly in editor mode.
///
/// The standalone editor example uses this to open a scene document supplied
/// from the command line or another launcher.
pub const EDITOR_OPEN_ENV: &str = "IGNIT_EDITOR_OPEN";

pub use crate::module::EDITOR_MODE_ENV;

/// Embedded launcher screen authored as a versioned RON UI document.
pub const LAUNCHER_UI_RON: &str = include_str!("launcher_ui.ron");

const UI_DOCUMENT_NAME: &str = "editor_launcher";
const RECENT_ROW_COUNT: usize = 8;
const RECENT_LIMIT: usize = 8;
const PROJECT_TEMPLATES: [&str; 3] = ["minimal-3d", "all-in-one", "minimal-2d"];

const TITLE_LABEL: &str = "launcher_title";
const SEARCH_FIELD: &str = "launcher_search";
const ADD_PROJECT_BUTTON: &str = "launcher_add_button";
const NEW_PROJECT_BUTTON: &str = "launcher_new_button";
const NEW_DIALOG: &str = "launcher_new_dialog";
const NEW_NAME_FIELD: &str = "launcher_new_name";
const NEW_FOLDER_FIELD: &str = "launcher_new_folder";
const NEW_LOCATION_FIELD: &str = "launcher_new_location";
const NEW_PATH_PREVIEW: &str = "launcher_new_path_preview";
const NEW_TEMPLATE_DROPDOWN: &str = "launcher_new_template";
const NEW_GIT_CHECKBOX: &str = "launcher_new_git_checkbox";
const NEW_CREATE_BUTTON: &str = "launcher_new_create";
const NEW_CANCEL_BUTTON: &str = "launcher_new_cancel";
const NEW_LOCATION_BROWSE_BUTTON: &str = "launcher_new_location_browse";
const LOG_DIALOG: &str = "launcher_log_dialog";
const LOG_TITLE: &str = "launcher_log_title";
const LOG_STATUS: &str = "launcher_log_status";
const LOG_PROGRESS: &str = "launcher_log_progress";
const LOG_TEXT: &str = "launcher_log_text";
const LOG_CLOSE_BUTTON: &str = "launcher_log_close";
const RECENT_EMPTY_LABEL: &str = "launcher_recent_empty";
const STATUS_LABEL: &str = "launcher_status";

/// Configuration for [`EditorLauncherModule`].
#[derive(Clone, Debug, Default)]
pub struct EditorLauncherSettings {
    /// Overrides the recent-projects RON store path.
    ///
    /// Defaults to `<config dir>/Ignit/editor_projects.ron`.
    pub recent_store_path: Option<PathBuf>,
    /// Overrides the RON launcher UI document source.
    pub ui_source: Option<String>,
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
    #[serde(default)]
    pinned: bool,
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

struct LaunchSession {
    child: Child,
    log_path: PathBuf,
    project_name: String,
    content_len: usize,
    last_poll: Instant,
    started_at: Option<Instant>,
    finished: Option<std::process::ExitStatus>,
}

struct LauncherState {
    recent_store_path: PathBuf,
    recent: Vec<RecentProject>,
    search: String,
    template_index: usize,
    init_git: bool,
    new_name: String,
    new_folder: String,
    folder_edited: bool,
    new_location: String,
    new_dialog_open: bool,
    log_dialog_open: bool,
    status: String,
    pending: Option<PendingTask>,
    launch: Option<LaunchSession>,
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
            search: String::new(),
            template_index: 0,
            init_git: true,
            new_name: String::new(),
            new_folder: String::new(),
            folder_edited: false,
            new_location: default_projects_dir().display().to_string(),
            new_dialog_open: false,
            log_dialog_open: false,
            status: "Ready".to_string(),
            pending: None,
            launch: None,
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
        self.sort_recent();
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

    fn sort_recent(&mut self) {
        self.recent.sort_by(|left, right| {
            right
                .pinned
                .cmp(&left.pinned)
                .then_with(|| right.last_opened.cmp(&left.last_opened))
        });
    }

    fn add_recent(&mut self, info: &ProjectInfo) {
        let path = info.root.display().to_string();
        let pinned = self
            .recent
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.pinned)
            .unwrap_or(false);
        self.recent.retain(|entry| entry.path != path);
        self.recent.insert(
            0,
            RecentProject {
                path,
                name: info.name.clone(),
                last_opened: unix_seconds(),
                pinned,
            },
        );
        self.recent.truncate(RECENT_LIMIT);
        self.sort_recent();
        self.save_recent();
    }

    fn remove_recent(&mut self, index: usize) {
        if index < self.recent.len() {
            self.recent.remove(index);
            self.save_recent();
        }
    }

    fn toggle_pin(&mut self, index: usize) {
        if let Some(entry) = self.recent.get_mut(index) {
            entry.pinned = !entry.pinned;
            let name = entry.name.clone();
            let pinned = entry.pinned;
            self.sort_recent();
            self.save_recent();
            self.status = if pinned {
                format!("Pinned {name}")
            } else {
                format!("Unpinned {name}")
            };
        }
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let query = self.search.trim().to_lowercase();
        self.recent
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.path.to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn path_preview(&self) -> String {
        let name = self.new_name.trim();
        let folder = if self.new_folder.trim().is_empty() {
            project_folder_slug(name)
        } else {
            self.new_folder.trim().to_string()
        };
        let folder = if folder.is_empty() {
            return "Project folder: —".to_string();
        } else {
            folder
        };
        let location = self.new_location.trim();
        if location.is_empty() {
            format!("Project folder: <parent>/{folder}")
        } else {
            match resolve_user_path(location) {
                Ok(parent) => format!("Project folder: {}", parent.join(&folder).display()),
                Err(_) => format!("Project folder: {location}/{folder}"),
            }
        }
    }
}

fn project_folder_slug(name: &str) -> String {
    let mut result = String::new();
    let mut pending_separator = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if pending_separator && !result.is_empty() {
                result.push('-');
            }
            pending_separator = false;
            result.push(ch.to_ascii_lowercase());
        } else if ch == '-' {
            if !result.is_empty() && !result.ends_with('-') {
                result.push('-');
            }
        } else if !result.is_empty() {
            pending_separator = true;
        }
    }
    result.trim_end_matches('-').to_string()
}

fn default_recent_store_path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ignit")
        .join("editor_projects.ron")
}

fn default_projects_dir() -> PathBuf {
    dirs::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ignit")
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

fn env_cli_override() -> Option<PathBuf> {
    std::env::var("IGNIT_CLI")
        .ok()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn cli_executable_name(version: &str) -> String {
    if cfg!(windows) {
        format!("ignit-{version}.exe")
    } else {
        format!("ignit-{version}")
    }
}

fn cached_cli_path_for(version: &str, cache_root: &Path) -> PathBuf {
    cache_root
        .join("Ignit")
        .join("bin")
        .join(cli_executable_name(version))
}

fn cached_cli_path() -> PathBuf {
    let cache_root = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    cached_cli_path_for(env!("CARGO_PKG_VERSION"), &cache_root)
}

fn find_existing_cli() -> Option<PathBuf> {
    let cached = cached_cli_path();
    if cached.is_file() {
        return Some(cached);
    }
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        for name in ["ignit", "ignit.exe"] {
            let candidate = directory.join(name);
            if candidate.is_file() {
                candidates.push(candidate);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            for name in ["ignit", "ignit.exe"] {
                let candidate = directory.join(name);
                if candidate.is_file() {
                    candidates.push(candidate);
                }
            }
        }
    }
    choose_newest_cli(candidates)
}

fn ensure_ignit_cli() -> Result<PathBuf, String> {
    if let Some(path) = env_cli_override() {
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "IGNIT_CLI points to a missing executable: {}",
            path.display()
        ));
    }
    if let Some(path) = find_existing_cli() {
        return Ok(path);
    }
    install_ignit_cli()
}

fn choose_newest_cli(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().max_by_key(|candidate| {
        fs::metadata(candidate)
            .and_then(|metadata| metadata.modified())
            .ok()
    })
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const RELEASE_TARGET: Option<&str> = Some("x86_64-unknown-linux-gnu");
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const RELEASE_TARGET: Option<&str> = Some("aarch64-unknown-linux-gnu");
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const RELEASE_TARGET: Option<&str> = Some("x86_64-pc-windows-gnu");
#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
const RELEASE_TARGET: Option<&str> = Some("aarch64-pc-windows-msvc");
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const RELEASE_TARGET: Option<&str> = Some("aarch64-apple-darwin");
#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "aarch64"),
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "aarch64"),
    all(target_os = "macos", target_arch = "aarch64")
)))]
const RELEASE_TARGET: Option<&str> = None;

fn cli_release_asset(version: &str, target: &str) -> String {
    format!("ignit-cli-{version}-{target}")
}

fn fetch_release_links(version: &str) -> Result<Vec<(String, String)>, String> {
    crate::ensure_rustls_provider();
    let url = format!("https://gitlab.com/api/v4/projects/ignit-gfx%2FIgnit/releases/v{version}");
    let mut response = ureq::get(&url)
        .call()
        .map_err(|error| format!("Could not fetch release metadata from {url}: {error}"))?;
    let mut source = String::new();
    response
        .body_mut()
        .as_reader()
        .read_to_string(&mut source)
        .map_err(|error| format!("Could not read release metadata: {error}"))?;
    let json: serde_json::Value = serde_json::from_str(&source)
        .map_err(|error| format!("Could not parse release metadata: {error}"))?;
    let links = json
        .get("assets")
        .and_then(|assets| assets.get("links"))
        .and_then(|links| links.as_array())
        .ok_or_else(|| "Release metadata has no asset links".to_string())?;
    Ok(links
        .iter()
        .filter_map(|link| {
            let name = link.get("name")?.as_str()?.to_string();
            let url = link
                .get("direct_asset_url")
                .or_else(|| link.get("url"))
                .and_then(|url| url.as_str())?
                .to_string();
            Some((name, url))
        })
        .collect())
}

fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    crate::ensure_rustls_provider();
    let mut response = ureq::get(url)
        .call()
        .map_err(|error| format!("Could not download {url}: {error}"))?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read {url}: {error}"))?;
    Ok(bytes)
}

fn hex_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn install_ignit_cli() -> Result<PathBuf, String> {
    let version = env!("CARGO_PKG_VERSION");
    let target = RELEASE_TARGET.ok_or_else(|| {
        format!(
            "The ignit CLI {version} was not found and this platform has no prebuilt release asset. \
             Install it with `cargo install ignit-cli --version {version}` or set IGNIT_CLI."
        )
    })?;
    let asset = cli_release_asset(version, target);
    let links = fetch_release_links(version).map_err(|error| {
        format!(
            "{error}. Install the CLI with `cargo install ignit-cli --version {version}` \
             or set IGNIT_CLI."
        )
    })?;
    let asset_url = links
        .iter()
        .find(|(name, _)| name == &asset || name.ends_with(&asset))
        .map(|(_, url)| url.clone())
        .ok_or_else(|| {
            format!(
                "Release v{version} has no {asset} asset. Install the CLI with \
                 `cargo install ignit-cli --version {version}` or set IGNIT_CLI."
            )
        })?;
    let bytes = download_bytes(&asset_url)?;
    if let Some((_, checksum_url)) = links
        .iter()
        .find(|(name, _)| name == "SHA256SUMS" || name.ends_with("SHA256SUMS"))
    {
        let checksum_text = String::from_utf8(download_bytes(checksum_url)?)
            .map_err(|error| format!("Invalid checksum file: {error}"))?;
        let expected = checksum_text
            .lines()
            .find_map(|line| {
                let mut parts = line.split_whitespace();
                let hash = parts.next()?;
                let name = parts.next().unwrap_or_default().trim_start_matches('*');
                (name == asset || name.ends_with(&asset)).then(|| hash.to_ascii_lowercase())
            })
            .ok_or_else(|| format!("SHA256SUMS has no entry for {asset}"))?;
        let actual = hex_digest(&bytes);
        if actual != expected {
            return Err(format!(
                "Checksum mismatch for {asset}: expected {expected}, got {actual}"
            ));
        }
    }
    let destination = cached_cli_path();
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let temporary =
        destination.with_extension(format!("{}tmp", if cfg!(windows) { "exe." } else { "" }));
    fs::write(&temporary, &bytes)
        .map_err(|error| format!("Could not write {}: {error}", temporary.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("Could not make CLI executable: {error}"))?;
    }
    fs::rename(&temporary, &destination).map_err(|error| {
        format!(
            "Could not install CLI at {}: {error}",
            destination.display()
        )
    })?;
    Ok(destination)
}

fn open_project_command(cli: &Path, root: &Path) -> Command {
    let mut command = Command::new(cli);
    command
        .arg("run")
        .current_dir(root)
        .env(EDITOR_MODE_ENV, "1");
    command
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(start) = start.filter(|directory| directory.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn pick_folder(_start: Option<&Path>) -> Option<PathBuf> {
    None
}

const MAX_LOG_BYTES: usize = 16_000;

fn launch_log_path() -> PathBuf {
    let root = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Ignit")
        .join("launcher-logs");
    root.join(format!(
        "launch-{}-{}.log",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ))
}

fn log_indicates_launch(log: &str) -> bool {
    log.lines().any(|line| line.contains("Running `"))
}

fn build_progress(log: &str) -> f32 {
    if log_indicates_launch(log) {
        return 1.0;
    }
    if log.lines().any(|line| line.contains("Finished")) {
        return 0.96;
    }
    let compiling = log
        .lines()
        .filter(|line| line.contains("Compiling") || line.contains("Checking"))
        .count() as f32;
    if compiling > 0.0 {
        (0.05 + 0.85 * (1.0 - (-0.18 * compiling).exp())).min(0.9)
    } else if log.trim().is_empty() {
        0.02
    } else {
        0.08
    }
}

fn tail_log(log: &str) -> String {
    if log.len() <= MAX_LOG_BYTES {
        return log.to_string();
    }
    let mut start = log.len() - MAX_LOG_BYTES;
    while start < log.len() && !log.is_char_boundary(start) {
        start += 1;
    }
    format!("… (earlier log hidden)\n{}", &log[start..])
}

fn init_project_command(
    cli: &Path,
    name: &str,
    project_path: &Path,
    template: &str,
    init_git: bool,
    engine_path: Option<&Path>,
    current_dir: &Path,
) -> Command {
    let mut command = Command::new(cli);
    command
        .arg("init")
        .arg(name)
        .arg("--yes")
        .arg("--project-path")
        .arg(project_path)
        .arg("--template")
        .arg(template)
        .current_dir(current_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if !init_git {
        command.arg("--no-git");
    }
    if let Some(engine_path) = engine_path {
        command.arg("--engine-path").arg(engine_path);
    }
    command
}

/// Returns the engine checkout that built this launcher, when it still exists.
///
/// Development builds of the standalone editor create projects against the
/// same engine checkout instead of whatever repository the CLI defaults to, so
/// the generated app has the matching editor-mode startup support.
fn local_engine_checkout() -> Option<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.parent()?.parent()?;
    (root.join("Crates/ignit/Cargo.toml").is_file() && root.join("Crates/cli/Cargo.toml").is_file())
        .then(|| root.to_path_buf())
}

fn request_close(world: &mut World) {
    if let Some(mut events) = world.get_resource_mut::<EngineEvents>() {
        events.push(EngineEvent::RequestClose);
    }
}

struct EditorLauncherSystem {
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
        self.poll_launch(world);

        let escape = world
            .get_resource::<UiFrameInput>()
            .map(|input| input.0.key_pressed(UiKey::Escape))
            .unwrap_or(false);
        if escape && self.state.new_dialog_open {
            close_new_dialog(world, &mut self.state);
        }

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
                    self.state.status = format!("Created {name}; building...");
                    self.start_launch(world, &info);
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
            UiEvent::ValueChanged { id, value, .. } => match id.as_str() {
                SEARCH_FIELD => self.state.search = value,
                NEW_NAME_FIELD => {
                    self.state.new_name = value;
                    if !self.state.folder_edited {
                        self.state.new_folder = project_folder_slug(&self.state.new_name);
                        set_text_field_value(world, NEW_FOLDER_FIELD, &self.state.new_folder);
                    }
                }
                NEW_FOLDER_FIELD => {
                    self.state.new_folder = value;
                    self.state.folder_edited = true;
                }
                NEW_LOCATION_FIELD => self.state.new_location = value,
                NEW_TEMPLATE_DROPDOWN => {
                    if let Ok(index) = value.parse::<usize>()
                        && index < PROJECT_TEMPLATES.len()
                    {
                        self.state.template_index = index;
                    }
                }
                NEW_GIT_CHECKBOX => {
                    self.state.init_git = value == "true";
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_click(&mut self, world: &mut World, id: &str) {
        if id == NEW_PROJECT_BUTTON {
            self.open_new_dialog(world);
            return;
        }
        if id == ADD_PROJECT_BUTTON {
            self.add_project_from_picker();
            return;
        }
        if id == NEW_CANCEL_BUTTON {
            close_new_dialog(world, &mut self.state);
            return;
        }
        if id == NEW_LOCATION_BROWSE_BUTTON {
            self.browse_new_location(world);
            return;
        }
        if id == NEW_CREATE_BUTTON {
            self.create_project(world);
            return;
        }
        if id == LOG_CLOSE_BUTTON {
            if self
                .state
                .launch
                .as_ref()
                .is_some_and(|session| session.finished.is_some())
            {
                close_log_dialog(world, &mut self.state);
            }
            return;
        }
        if let Some(view_index) = recent_index(id, "launcher_recent_star_") {
            if let Some(actual) = self.state.filtered_indices().get(view_index).copied() {
                self.state.toggle_pin(actual);
            }
            return;
        }
        if let Some(view_index) = recent_index(id, "launcher_recent_open_") {
            let Some(actual) = self.state.filtered_indices().get(view_index).copied() else {
                return;
            };
            let Some(entry) = self.state.recent.get(actual).cloned() else {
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
        if let Some(view_index) = recent_index(id, "launcher_recent_remove_")
            && let Some(actual) = self.state.filtered_indices().get(view_index).copied()
        {
            self.state.remove_recent(actual);
        }
    }

    fn open_new_dialog(&mut self, world: &mut World) {
        self.state.new_dialog_open = true;
        self.state.template_index = 0;
        self.state.init_git = true;
        self.state.new_name.clear();
        self.state.new_folder.clear();
        self.state.folder_edited = false;
        self.state.new_location = default_projects_dir().display().to_string();
        set_text_field_value(world, NEW_NAME_FIELD, "");
        set_text_field_value(world, NEW_FOLDER_FIELD, "");
        set_text_field_value(world, NEW_LOCATION_FIELD, &self.state.new_location);
        set_dropdown_selected(world, NEW_TEMPLATE_DROPDOWN, 0);
        set_checkbox_checked(world, NEW_GIT_CHECKBOX, true);
        set_modal_visible(world, NEW_DIALOG, true);
        if let Some(handle) = UiHandle::find(world, &UiId::from(NEW_NAME_FIELD)) {
            handle.focus(world);
        }
    }

    fn browse_new_location(&mut self, world: &mut World) {
        let start = resolve_user_path(&text_field_value(world, NEW_LOCATION_FIELD))
            .ok()
            .filter(|directory| directory.is_dir());
        let Some(selected) = pick_folder(start.as_deref()) else {
            return;
        };
        let display = selected.display().to_string();
        self.state.new_location = display.clone();
        set_text_field_value(world, NEW_LOCATION_FIELD, &display);
    }

    fn add_project_from_picker(&mut self) {
        let start = dirs::home_dir();
        let Some(selected) = pick_folder(start.as_deref()) else {
            return;
        };
        match validate_project_root(&selected) {
            Ok(info) => {
                self.state.add_recent(&info);
                self.state.status = format!("Added {} to projects", info.name);
            }
            Err(error) => self.state.status = error,
        }
    }

    fn open_project(&mut self, world: &mut World, info: &ProjectInfo) {
        self.start_launch(world, info);
    }

    fn start_launch(&mut self, world: &mut World, info: &ProjectInfo) {
        if self
            .state
            .launch
            .as_ref()
            .is_some_and(|session| session.finished.is_none())
        {
            self.state.status = "A project is already building...".to_string();
            return;
        }
        close_new_dialog(world, &mut self.state);
        let log_path = launch_log_path();
        if let Some(parent) = log_path.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            self.state.status = format!("Could not create log directory: {error}");
            return;
        }
        let stdout = match fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&log_path)
        {
            Ok(file) => file,
            Err(error) => {
                self.state.status = format!("Could not create launch log: {error}");
                return;
            }
        };
        let stderr = match fs::OpenOptions::new().append(true).open(&log_path) {
            Ok(file) => file,
            Err(error) => {
                self.state.status = format!("Could not open launch log: {error}");
                return;
            }
        };
        let cli = match ensure_ignit_cli() {
            Ok(cli) => cli,
            Err(error) => {
                self.state.status = error;
                return;
            }
        };
        let mut command = open_project_command(&cli, &info.root);
        command
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        match command.spawn() {
            Ok(child) => {
                self.state.launch = Some(LaunchSession {
                    child,
                    log_path,
                    project_name: info.name.clone(),
                    content_len: 0,
                    last_poll: Instant::now() - Duration::from_secs(1),
                    started_at: None,
                    finished: None,
                });
                self.state.log_dialog_open = true;
                self.state.status = format!("Building {}...", info.name);
                set_label(world, LOG_TITLE, format!("Building {}", info.name));
                set_label(
                    world,
                    LOG_STATUS,
                    "Running ignit run in the background — build logs stream below.",
                );
                set_text_field_value(world, LOG_TEXT, "");
                set_progress(world, LOG_PROGRESS, 0.0);
                set_text_color(world, LOG_TITLE, "text");
                set_text_color(world, LOG_STATUS, "text_muted");
                set_text_color(world, LOG_TEXT, "text");
                set_visible(world, LOG_CLOSE_BUTTON, false);
                set_modal_visible(world, LOG_DIALOG, true);
                if let Some(handle) = UiHandle::find(world, &UiId::from(LOG_TEXT)) {
                    handle.focus(world);
                }
            }
            Err(error) => {
                self.state.status = format!("Could not run {}: {error}", cli.display());
            }
        }
    }

    fn poll_launch(&mut self, world: &mut World) {
        let mut launched = false;
        let mut finished = None;
        let mut new_content = None;
        let mut just_started = false;
        if let Some(session) = &mut self.state.launch {
            if session.finished.is_some() {
                return;
            }
            if session.last_poll.elapsed() < Duration::from_millis(100) {
                return;
            }
            session.last_poll = Instant::now();
            let content = fs::read(&session.log_path)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default();
            if content.len() != session.content_len {
                session.content_len = content.len();
                new_content = Some(content.clone());
            }
            let exit = session.child.try_wait().ok().flatten();
            if session.started_at.is_none() && log_indicates_launch(&content) {
                session.started_at = Some(Instant::now());
                just_started = true;
            }
            if let Some(started_at) = session.started_at {
                if let Some(status) = exit {
                    let final_content = fs::read(&session.log_path)
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                        .unwrap_or(content);
                    new_content = Some(final_content);
                    if status.success() {
                        launched = true;
                    } else {
                        finished = Some(status);
                    }
                } else if started_at.elapsed() >= Duration::from_millis(900) {
                    launched = true;
                }
            } else if let Some(status) = exit {
                let final_content = fs::read(&session.log_path)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or(content);
                new_content = Some(final_content);
                finished = Some(status);
            }
        }
        if let Some(content) = new_content {
            set_text_field_value(world, LOG_TEXT, &tail_log(&content));
            set_progress(world, LOG_PROGRESS, build_progress(&content));
        }
        if just_started {
            set_label(
                world,
                LOG_STATUS,
                "Application started — closing launcher...",
            );
            set_text_color(world, LOG_TITLE, "success");
        }
        if launched {
            set_modal_visible(world, LOG_DIALOG, false);
            self.state.log_dialog_open = false;
            self.state.launch = None;
            request_close(world);
            return;
        }
        if let Some(status) = finished {
            let (name, after_launch) = self
                .state
                .launch
                .as_ref()
                .map(|session| (session.project_name.clone(), session.started_at.is_some()))
                .unwrap_or_else(|| ("project".to_string(), false));
            if let Some(session) = &mut self.state.launch {
                session.finished = Some(status);
            }
            let label = if after_launch {
                "Launch failed"
            } else {
                "Build failed"
            };
            self.state.status = format!("{label} for {name}");
            set_label(world, LOG_TITLE, format!("{label} — {name}"));
            set_label(
                world,
                LOG_STATUS,
                format!("ignit run exited with {status}. Review the output above."),
            );
            set_progress(world, LOG_PROGRESS, 0.0);
            set_text_color(world, LOG_TITLE, "danger");
            set_text_color(world, LOG_STATUS, "danger");
            set_visible(world, LOG_CLOSE_BUTTON, true);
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
        let folder = text_field_value(world, NEW_FOLDER_FIELD).trim().to_string();
        if folder.is_empty() {
            self.state.status = "Enter a project folder name".to_string();
            return;
        }
        if folder == "." || folder == ".." || folder.contains('/') || folder.contains('\\') {
            self.state.status = "Project folder must not contain path separators".to_string();
            return;
        }
        if folder.chars().any(char::is_control) {
            self.state.status = "Project folder must not contain control characters".to_string();
            return;
        }
        let location_text = text_field_value(world, NEW_LOCATION_FIELD);
        let parent = if location_text.trim().is_empty() {
            default_projects_dir()
        } else {
            match resolve_user_path(&location_text) {
                Ok(parent) => parent,
                Err(error) => {
                    self.state.status = error;
                    return;
                }
            }
        };
        let root = parent.join(&folder);
        if root.exists() {
            self.state.status = format!("Destination already exists: {}", root.display());
            return;
        }
        let template = PROJECT_TEMPLATES
            .get(self.state.template_index)
            .copied()
            .unwrap_or(PROJECT_TEMPLATES[0]);
        let current_dir = std::env::current_dir().unwrap_or_else(|_| parent.clone());
        let cli = match ensure_ignit_cli() {
            Ok(cli) => cli,
            Err(error) => {
                self.state.status = error;
                return;
            }
        };
        let engine_path = local_engine_checkout();
        let mut command = init_project_command(
            &cli,
            &name,
            &root,
            template,
            self.state.init_git,
            engine_path.as_deref(),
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
                close_new_dialog(world, &mut self.state);
            }
            Err(error) => {
                self.state.status = format!("Could not run {}: {error}", cli.display());
            }
        }
    }
}

fn close_new_dialog(world: &mut World, state: &mut LauncherState) {
    state.new_dialog_open = false;
    set_modal_visible(world, NEW_DIALOG, false);
}

fn close_log_dialog(world: &mut World, state: &mut LauncherState) {
    state.log_dialog_open = false;
    state.launch = None;
    set_modal_visible(world, LOG_DIALOG, false);
}

fn recent_index(id: &str, prefix: &str) -> Option<usize> {
    id.strip_prefix(prefix)?.parse().ok()
}

fn set_modal_visible(world: &mut World, id: &str, open: bool) -> bool {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return false;
    };
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::Modal { open: current } = &mut widget.spec
    {
        *current = open;
    }
    if let Some(store) = world.get_component_store_mut::<UiStyle>()
        && let Some(style) = store.get_mut_store().get_component_mut(handle.entity.index)
    {
        style.visible = Some(open);
    }
    mark_ui_dirty(
        world,
        handle.entity,
        UiDirty::LAYOUT | UiDirty::PAINT | UiDirty::FOCUS,
    );
    true
}

fn set_text_field_value(world: &mut World, id: &str, value: &str) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>() {
        let store = store.get_mut_store();
        if let Some(widget) = store.get_component_mut(handle.entity.index)
            && let UiWidgetSpec::TextBox { value: current, .. } = &mut widget.spec
            && current != value
        {
            *current = value.to_string();
            widget.cursor = value.len();
            widget.anchor = value.len();
            widget.scroll_x = 0.0;
            widget.scroll_y = 0.0;
            changed = true;
        }
    }
    let text_changed = world
        .get_component_store::<UiText>()
        .and_then(|store| {
            store
                .get_component(handle.entity.index)
                .map(|text| text.value.clone())
        })
        .is_none_or(|current| current != value);
    if text_changed {
        let _ = world.attach_component(&handle.entity, UiText::new(value));
        changed = true;
    }
    if changed {
        mark_ui_dirty(
            world,
            handle.entity,
            UiDirty::TEXT | UiDirty::LAYOUT | UiDirty::PAINT,
        );
    }
}

fn set_checkbox_checked(world: &mut World, id: &str, checked: bool) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::Checkbox {
            checked: current, ..
        } = &mut widget.spec
    {
        *current = checked;
        changed = true;
    }
    if changed {
        mark_ui_dirty(world, handle.entity, UiDirty::PAINT);
    }
}

fn set_dropdown_selected(world: &mut World, id: &str, selected: usize) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::Dropdown {
            selected: current,
            open,
            ..
        } = &mut widget.spec
    {
        *current = selected;
        *open = false;
        changed = true;
    }
    if changed {
        mark_ui_dirty(world, handle.entity, UiDirty::LAYOUT | UiDirty::PAINT);
    }
}

fn mark_ui_dirty(world: &mut World, entity: ignit_ecs::Entity, bits: UiDirty) {
    if let Some(store) = world.get_component_store_mut::<UiDirty>() {
        let store = store.get_mut_store();
        let next = store
            .get_component(entity.index)
            .copied()
            .unwrap_or_default()
            | bits;
        store.attach(entity.index, next);
    }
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

fn set_text_color(world: &mut World, id: &str, token: &str) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    handle.update_style(world, |style| {
        let mut text = style.text.clone().unwrap_or_default();
        text.color = UiColor::token(token);
        style.text = Some(text);
    });
}

fn set_progress(world: &mut World, id: &str, value: f32) {
    let Some(handle) = UiHandle::find(world, &UiId::from(id)) else {
        return;
    };
    let mut changed = false;
    if let Some(store) = world.get_component_store_mut::<UiWidget>()
        && let Some(widget) = store.get_mut_store().get_component_mut(handle.entity.index)
        && let UiWidgetSpec::ProgressBar { value: current } = &mut widget.spec
    {
        *current = value.clamp(0.0, 1.0);
        changed = true;
    }
    if changed {
        mark_ui_dirty(world, handle.entity, UiDirty::PAINT);
    }
}

fn sync_launcher_ui(world: &mut World, state: &mut LauncherState) {
    if world.get_resource::<UiForest>().is_none() {
        return;
    }
    let mut signature = format!(
        "{}|{}|{}|{}|{}|{}",
        state.status,
        state.search,
        state.template_index,
        state.init_git,
        if state.new_dialog_open { "new" } else { "" },
        state.path_preview(),
    );
    for entry in &state.recent {
        signature.push('|');
        signature.push_str(&entry.path);
        signature.push_str(if entry.pinned { ":p" } else { ":u" });
    }
    if signature == state.signature {
        return;
    }
    state.signature = signature;

    set_label(world, TITLE_LABEL, "Ignit Editor");
    set_label(world, STATUS_LABEL, state.status.clone());
    set_label(world, NEW_PATH_PREVIEW, state.path_preview());

    let filtered = state.filtered_indices();
    set_visible(world, RECENT_EMPTY_LABEL, filtered.is_empty());
    if state.recent.is_empty() {
        set_label(
            world,
            RECENT_EMPTY_LABEL,
            "No projects yet. Add an existing project or create a new one.",
        );
    } else if filtered.is_empty() {
        set_label(world, RECENT_EMPTY_LABEL, "No projects match your search.");
    }

    for row in 0..RECENT_ROW_COUNT {
        let row_id = format!("launcher_recent_row_{row}");
        let visible = row < filtered.len();
        set_visible(world, &row_id, visible);
        if let Some(entry) = filtered.get(row).and_then(|index| state.recent.get(*index)) {
            let missing = validate_project_root(Path::new(&entry.path)).is_err();
            let label = if missing {
                format!("{} — {} (missing)", entry.name, entry.path)
            } else {
                format!("{} — {}", entry.name, entry.path)
            };
            set_label(world, &format!("launcher_recent_label_{row}"), label);
            set_label(
                world,
                &format!("launcher_recent_star_{row}"),
                if entry.pinned { "★" } else { "☆" },
            );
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
            TITLE_LABEL,
            SEARCH_FIELD,
            ADD_PROJECT_BUTTON,
            NEW_PROJECT_BUTTON,
            NEW_DIALOG,
            NEW_NAME_FIELD,
            NEW_FOLDER_FIELD,
            NEW_LOCATION_FIELD,
            NEW_PATH_PREVIEW,
            NEW_TEMPLATE_DROPDOWN,
            NEW_GIT_CHECKBOX,
            NEW_CREATE_BUTTON,
            NEW_CANCEL_BUTTON,
            NEW_LOCATION_BROWSE_BUTTON,
            LOG_DIALOG,
            LOG_TITLE,
            LOG_STATUS,
            LOG_PROGRESS,
            LOG_TEXT,
            LOG_CLOSE_BUTTON,
            RECENT_EMPTY_LABEL,
            STATUS_LABEL,
        ] {
            assert!(
                UiHandle::find(&world, &UiId::from(id)).is_some(),
                "missing launcher node {id}"
            );
        }
    }

    #[test]
    fn recent_projects_round_trip_and_deduplicate() {
        let directory = temp_dir("recent");
        let store = directory.join("editor_projects.ron");
        let settings = EditorLauncherSettings {
            recent_store_path: Some(store.clone()),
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

        let mut loaded = LauncherState::new(&settings);
        loaded.ensure_loaded().unwrap();
        assert_eq!(loaded.recent.len(), 2);
        assert_eq!(loaded.recent[0].path, info_a.root.display().to_string());

        loaded.remove_recent(0);
        assert_eq!(loaded.recent.len(), 1);
        assert_eq!(loaded.recent[0].name, "beta");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn pinned_projects_sort_first_and_persist() {
        let directory = temp_dir("pin");
        let store = directory.join("editor_projects.ron");
        let settings = EditorLauncherSettings {
            recent_store_path: Some(store.clone()),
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
        state.add_recent(&info_a);
        state.add_recent(&info_b);
        assert_eq!(state.recent[0].name, "beta");
        let alpha_index = state
            .recent
            .iter()
            .position(|entry| entry.name == "alpha")
            .unwrap();
        state.toggle_pin(alpha_index);
        assert_eq!(state.recent[0].name, "alpha");
        assert!(state.recent[0].pinned);
        let mut reloaded = LauncherState::new(&settings);
        reloaded.ensure_loaded().unwrap();
        assert_eq!(reloaded.recent[0].name, "alpha");
        assert!(reloaded.recent[0].pinned);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn search_filters_by_name_and_path() {
        let directory = temp_dir("search");
        let settings = EditorLauncherSettings {
            recent_store_path: Some(directory.join("recent.ron")),
            ..Default::default()
        };
        let mut state = LauncherState::new(&settings);
        state.ensure_loaded().unwrap();
        let project_a = directory.join("alpha");
        let project_b = directory.join("beta");
        make_project(&project_a, "alpha-game");
        make_project(&project_b, "beta-tool");
        state.add_recent(&validate_project_root(&project_a).unwrap());
        state.add_recent(&validate_project_root(&project_b).unwrap());
        state.search = "alpha".to_string();
        assert_eq!(state.filtered_indices(), vec![1]);
        state.search = "tool".to_string();
        assert_eq!(state.filtered_indices(), vec![0]);
        state.search = "missing".to_string();
        assert!(state.filtered_indices().is_empty());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn default_projects_dir_is_under_home_ignit() {
        let directory = default_projects_dir();
        assert_eq!(
            directory.file_name().and_then(|name| name.to_str()),
            Some("Ignit")
        );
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
        assert_eq!(args, ["run"]);
        assert_eq!(command.get_current_dir(), Some(root.as_path()));
        let editor = command
            .get_envs()
            .find(|(key, _)| key.to_string_lossy() == EDITOR_MODE_ENV)
            .and_then(|(_, value)| value);
        assert_eq!(editor, Some(std::ffi::OsStr::new("1")));
    }

    #[test]
    fn cached_cli_path_is_versioned() {
        let root = PathBuf::from("/tmp/ignit-cache");
        let path = cached_cli_path_for("1.2.3", &root);
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("ignit-1.2.3"));
        assert!(path.starts_with(root.join("Ignit").join("bin")));
        assert_eq!(
            cli_release_asset("1.2.3", "x86_64-unknown-linux-gnu"),
            "ignit-cli-1.2.3-x86_64-unknown-linux-gnu"
        );
    }

    #[test]
    fn newest_cli_candidate_wins() {
        let directory = temp_dir("cli");
        let stale = directory.join("ignit");
        let fresh = directory.join("ignit-fresh");
        fs::write(&stale, "stale").unwrap();
        fs::write(&fresh, "fresh").unwrap();
        // Give the fresh candidate a clearly later modification time.
        let later = SystemTime::now() + Duration::from_secs(5);
        let file = fs::OpenOptions::new().write(true).open(&fresh).unwrap();
        file.set_modified(later).unwrap();
        let selected = choose_newest_cli(vec![stale.clone(), fresh.clone()]).unwrap();
        assert_eq!(selected, fresh);
        assert_eq!(choose_newest_cli(vec![stale.clone()]), Some(stale));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn project_creator_decouples_folder_from_name() {
        let project_path = PathBuf::from("/tmp/My Projects/my-game");
        let cwd = PathBuf::from("/tmp/current");
        let command = init_project_command(
            Path::new("ignit"),
            "My Game",
            &project_path,
            "minimal-3d",
            true,
            None,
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
                "My Game",
                "--yes",
                "--project-path",
                "/tmp/My Projects/my-game",
                "--template",
                "minimal-3d"
            ]
        );

        let mut state = LauncherState::new(&EditorLauncherSettings::default());
        state.new_name = "My Game".to_string();
        state.new_location = "/tmp/My Projects".to_string();
        assert_eq!(
            state.path_preview(),
            "Project folder: /tmp/My Projects/my-game"
        );
        state.new_folder = "my-custom-folder".to_string();
        assert_eq!(
            state.path_preview(),
            "Project folder: /tmp/My Projects/my-custom-folder"
        );
        assert_eq!(project_folder_slug("My   Game!"), "my-game");
        assert_eq!(project_folder_slug("my-game"), "my-game");
    }

    #[test]
    fn init_project_command_maps_form_fields() {
        let project_path = PathBuf::from("/tmp/projects/my-game");
        let cwd = PathBuf::from("/tmp/current");
        let command = init_project_command(
            Path::new("ignit"),
            "my-game",
            &project_path,
            "minimal-3d",
            false,
            Some(Path::new("/tmp/engine")),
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
                "--project-path",
                "/tmp/projects/my-game",
                "--template",
                "minimal-3d",
                "--no-git",
                "--engine-path",
                "/tmp/engine"
            ]
        );
        assert_eq!(command.get_current_dir(), Some(cwd.as_path()));
    }

    #[test]
    fn launch_log_detection_and_tail_helpers() {
        assert!(log_indicates_launch(
            "   Compiling demo v0.1.0\n   Finished dev\n    Running `target/debug/demo_desktop`\n"
        ));
        assert!(!log_indicates_launch("error[E0560]: missing field\n"));
        let early = build_progress("");
        let compiling = build_progress("   Compiling a v0.1.0\n   Compiling b v0.1.0\n");
        let finished = build_progress("    Finished `dev` profile\n");
        let running = build_progress("    Running `target/debug/demo`\n");
        assert!(early < compiling && compiling < finished && finished < running);
        let long = "x".repeat(MAX_LOG_BYTES + 20);
        let tail = tail_log(&long);
        assert!(tail.starts_with("… (earlier log hidden)\n"));
        assert!(tail.ends_with("xxxxxxxxxxxxxxxxxxxx"));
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
    fn log_modal_stays_visible_while_log_updates() {
        let document = UiDocument::from_source(LAUNCHER_UI_RON, DocumentFormat::Ron).unwrap();
        let mut world = World::new();
        ignit_ui::init(&mut world);
        ignit_ui::spawn_document(&mut world, &document, Some(UI_DOCUMENT_NAME)).unwrap();
        let mut measure = ignit_ui::UiFallbackTextMeasure;
        ignit_ui::update(&mut world, &mut measure);
        set_modal_visible(&mut world, LOG_DIALOG, true);
        let handle = UiHandle::find(&world, &UiId::from(LOG_DIALOG)).unwrap();
        for index in 0..4 {
            set_text_field_value(
                &mut world,
                LOG_TEXT,
                &format!("line {index}\nerror E0560: missing field\n").repeat(index + 1),
            );
            set_progress(&mut world, LOG_PROGRESS, 0.25 * index as f32);
            ignit_ui::update(&mut world, &mut measure);
            let style_visible = world
                .get_component_store::<UiStyle>()
                .and_then(|store| {
                    store
                        .get_component(handle.entity.index)
                        .and_then(|style| style.visible)
                })
                .unwrap_or(false);
            let computed_visible = world
                .get_component_store::<ignit_ui::UiComputed>()
                .and_then(|store| {
                    store
                        .get_component(handle.entity.index)
                        .map(|computed| computed.visible)
                })
                .unwrap_or(false);
            assert!(style_visible, "log dialog style hidden on frame {index}");
            assert!(
                computed_visible,
                "log dialog computed hidden on frame {index}"
            );
        }
    }

    #[test]
    fn modal_visibility_switches_widget_state_and_style() {
        let document = UiDocument::from_source(LAUNCHER_UI_RON, DocumentFormat::Ron).unwrap();
        let mut world = World::new();
        ignit_ui::init(&mut world);
        ignit_ui::spawn_document(&mut world, &document, Some(UI_DOCUMENT_NAME)).unwrap();
        assert!(set_modal_visible(&mut world, NEW_DIALOG, true));
        let handle = UiHandle::find(&world, &UiId::from(NEW_DIALOG)).unwrap();
        let open = world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(handle.entity.index)
                    .map(|widget| matches!(widget.spec, UiWidgetSpec::Modal { open: true }))
            })
            .unwrap_or(false);
        assert!(open);
        set_modal_visible(&mut world, NEW_DIALOG, false);
        let closed = world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(handle.entity.index)
                    .map(|widget| matches!(widget.spec, UiWidgetSpec::Modal { open: false }))
            })
            .unwrap_or(false);
        assert!(closed);
    }

    #[test]
    fn text_and_checkbox_helpers_update_widgets() {
        let document = UiDocument::from_source(LAUNCHER_UI_RON, DocumentFormat::Ron).unwrap();
        let mut world = World::new();
        ignit_ui::init(&mut world);
        ignit_ui::spawn_document(&mut world, &document, Some(UI_DOCUMENT_NAME)).unwrap();
        set_text_field_value(&mut world, NEW_NAME_FIELD, "Demo");
        assert_eq!(text_field_value(&world, NEW_NAME_FIELD), "Demo");
        set_checkbox_checked(&mut world, NEW_GIT_CHECKBOX, false);
        let handle = UiHandle::find(&world, &UiId::from(NEW_GIT_CHECKBOX)).unwrap();
        let checked = world
            .get_component_store::<UiWidget>()
            .and_then(|store| {
                store
                    .get_component(handle.entity.index)
                    .map(|widget| matches!(widget.spec, UiWidgetSpec::Checkbox { checked: false }))
            })
            .unwrap_or(false);
        assert!(checked);
    }
}
