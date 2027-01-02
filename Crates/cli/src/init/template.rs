use anyhow::{Context, Result, bail};
use std::fs;
use std::path::Path;
use std::process::Command;

use super::naming;
use super::prompt::{EngineSource, ProjectConfig};

pub fn generate_project(project_dir: &Path, config: &ProjectConfig) -> Result<()> {
    fs::create_dir_all(project_dir.join("src"))?;

    generate_lib_rs(project_dir, config)?;
    generate_cargo_toml(project_dir, config)?;
    generate_ignit_toml(project_dir, config)?;
    generate_main_rs(project_dir, config)?;
    generate_gitignore(project_dir)?;

    // Create the Assets/ directory for project-owned assets. Desktop builds
    // resolve runtime paths against <cwd>/Assets and Android bundles this
    // directory into the APK.
    fs::create_dir_all(project_dir.join("Assets"))?;
    fs::write(project_dir.join("Assets").join(".gitkeep"), "")
        .context("Failed to write Assets/.gitkeep")?;

    // Assets/Sources holds authoring files that `ignit convert` turns into
    // runtime glTF under Assets/Models. Both are created up front so projects
    // can drop files in without creating the layout by hand.
    for directory in ["Sources", "Models"] {
        let path = project_dir.join("Assets").join(directory);
        fs::create_dir_all(&path)
            .with_context(|| format!("Failed to create {}", path.display()))?;
        fs::write(path.join(".gitkeep"), "")
            .with_context(|| format!("Failed to write {}/.gitkeep", path.display()))?;
    }

    // The all-in-one template ships its own scene and helmet model. Embedding
    // them keeps generated projects runnable when the CLI was installed from a
    // git checkout, where no Examples/ directory exists on disk.
    if config.template == "all-in-one" {
        write_all_in_one_assets(project_dir)?;
    }

    Ok(())
}

/// Writes a project `.gitignore` for build outputs and logs.
fn generate_gitignore(project_dir: &Path) -> Result<()> {
    const GITIGNORE: &str = r#"# Rust
/target/

# Generated Android project
/Android/

# Generated iOS project and Xcode build output
/iOS/
/Build/

# Cargo state
/.cargo/

# Logs
*.log
Logs/

"#;

    fs::write(project_dir.join(".gitignore"), GITIGNORE).context("Failed to write .gitignore")?;
    Ok(())
}

/// Initializes a Git repository unless the project is already inside one.
pub fn init_git(project_dir: &Path) -> Result<()> {
    if git_says_inside_worktree(project_dir) {
        println!("Project is already inside a Git repository.");
        return Ok(());
    }

    match Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(project_dir)
        .status()
    {
        Ok(status) if status.success() => println!("Initialized Git repository."),
        Ok(status) => bail!("git init failed with status {status}"),
        Err(error) => println!("Git not available; skipping repository initialization: {error}"),
    }

    Ok(())
}

fn git_says_inside_worktree(project_dir: &Path) -> bool {
    Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(project_dir)
        .output()
        .map(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
        })
        .unwrap_or(false)
}

fn write_all_in_one_assets(project_dir: &Path) -> Result<()> {
    fs::write(
        project_dir.join("src").join("custom_shader.wgsl"),
        ALL_IN_ONE_CUSTOM_SHADER,
    )
    .context("Failed to write src/custom_shader.wgsl")?;

    let assets = project_dir.join("Assets");

    fs::create_dir_all(assets.join("Scenes")).context("Failed to create Assets/Scenes")?;
    fs::write(
        assets.join("Scenes").join("procgeo_demo.ron"),
        ALL_IN_ONE_SCENE,
    )
    .context("Failed to write Assets/Scenes/procgeo_demo.ron")?;

    fs::create_dir_all(assets.join("Models")).context("Failed to create Assets/Models")?;
    fs::write(
        assets.join("Models").join("DamagedHelmet.glb"),
        ALL_IN_ONE_HELMET,
    )
    .context("Failed to write Assets/Models/DamagedHelmet.glb")?;
    for (name, bytes) in [
        ("Fox-Survey.glb", ALL_IN_ONE_FOX_SURVEY),
        ("Fox-Walk.glb", ALL_IN_ONE_FOX_WALK),
        ("Fox-Run.glb", ALL_IN_ONE_FOX_RUN),
    ] {
        fs::write(assets.join("Models").join(name), bytes)
            .with_context(|| format!("Failed to write Assets/Models/{name}"))?;
    }
    fs::write(assets.join("Models").join("CREDITS.md"), ALL_IN_ONE_CREDITS)
        .context("Failed to write Assets/Models/CREDITS.md")?;

    fs::create_dir_all(assets.join("Textures")).context("Failed to create Assets/Textures")?;
    for (name, bytes) in [
        ("marble_albedo.png", ALL_IN_ONE_MARBLE_ALBEDO),
        ("marble_roughness.png", ALL_IN_ONE_MARBLE_ROUGHNESS),
    ] {
        fs::write(assets.join("Textures").join(name), bytes)
            .with_context(|| format!("Failed to write Assets/Textures/{name}"))?;
    }
    fs::write(
        assets.join("Textures").join("ignit-bc1.dds"),
        ALL_IN_ONE_DDS,
    )
    .context("Failed to write Assets/Textures/ignit-bc1.dds")?;

    fs::create_dir_all(assets.join("Audio")).context("Failed to create Assets/Audio")?;
    fs::write(
        assets.join("Audio").join("room_ambience.wav"),
        ALL_IN_ONE_AUDIO_AMBIENCE,
    )
    .context("Failed to write Assets/Audio/room_ambience.wav")?;
    fs::write(
        assets.join("Audio").join("room_enter.wav"),
        ALL_IN_ONE_AUDIO_CHIME,
    )
    .context("Failed to write Assets/Audio/room_enter.wav")?;
    fs::write(
        assets.join("Audio").join("hrtf_ping.wav"),
        ALL_IN_ONE_AUDIO_PING,
    )
    .context("Failed to write Assets/Audio/hrtf_ping.wav")?;
    fs::write(
        assets.join("Audio").join("CREDITS.md"),
        ALL_IN_ONE_AUDIO_CREDITS,
    )
    .context("Failed to write Assets/Audio/CREDITS.md")?;

    Ok(())
}

fn cargo_toml(config: &ProjectConfig) -> String {
    let cargo_name = naming::cargo_package_name(&config.project_name);
    let bin_name = naming::bin_name(&cargo_name);
    let lib_name = naming::lib_name(&cargo_name);

    // The all-in-one template runs the Rapier 3D exhibit in its physics room
    // and minimal-2d showcases the Rapier 2D backend, so both generated
    // projects need their opt-in backend feature.
    let features = match config.template.as_str() {
        "all-in-one" => r#", features = ["physics3d"]"#,
        "minimal-2d" => r#", features = ["physics2d"]"#,
        _ => "",
    };

    let ignit_dep = match &config.engine_source {
        EngineSource::CratesIo => {
            if features.is_empty() {
                format!(r#"ignit = "{}""#, env!("CARGO_PKG_VERSION"))
            } else {
                format!(
                    r#"ignit = {{ version = "{}"{features} }}"#,
                    env!("CARGO_PKG_VERSION")
                )
            }
        }
        EngineSource::Git { repo, branch } => {
            format!(r#"ignit = {{ git = "{repo}", branch = "{branch}"{features} }}"#)
        }
        EngineSource::Path(path) => {
            format!(r#"ignit = {{ path = "{path}/Crates/ignit"{features} }}"#)
        }
    };

    format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "{bin_name}"
path = "src/main.rs"

[lib]
name = "{lib_name}"
crate-type = ["cdylib", "staticlib", "lib"]

[dependencies]
{ignit_dep}
"#,
        name = cargo_name,
        bin_name = bin_name,
        lib_name = lib_name,
        ignit_dep = ignit_dep,
    )
}

fn generate_cargo_toml(project_dir: &Path, config: &ProjectConfig) -> Result<()> {
    fs::write(project_dir.join("Cargo.toml"), cargo_toml(config))
        .context("Failed to write Cargo.toml")?;

    Ok(())
}

fn generate_ignit_toml(project_dir: &Path, config: &ProjectConfig) -> Result<()> {
    let content = format!(
        r#"[ignit]

[assets]
# Authoring files in Assets/Sources are converted to runtime glTF in
# Assets/Models by `ignit convert` (also run by `ignit build`/`ignit run`).
# Omit blender_version to use the CLI's default LTS build.
# blender_version = "4.5"
# blender_path = "/usr/bin/blender"
# sources_dir = "Assets/Sources"
# models_dir = "Assets/Models"

[android]
# SDK versions are filled in on the first `ignit build android`.
package = "{package}"
targets = ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"]
apk_mode = "multiarch"
ndk_version = "26.2.11394342"
screen_orientation = "sensorLandscape"

# Signing configuration for release APKs (optional)
# If not specified, a debug keystore will be automatically generated
# keystore_path = "keystore/release.keystore"
# keystore_password = "your_keystore_password"
# key_alias = "your_key_alias"
# key_password = "your_key_password"

[ios]
# The deployment target is filled in on the first `ignit build ios`.
bundle_id = "{package}"
app_name = "{app_name}"
"#,
        package = config.package_name,
        app_name = escape_toml_string(&config.project_name),
    );

    fs::write(project_dir.join("Ignit.toml"), content).context("Failed to write Ignit.toml")?;

    Ok(())
}

fn generate_lib_rs(project_dir: &Path, config: &ProjectConfig) -> Result<()> {
    let content = template_lib_source(&config.template)?;

    fs::write(project_dir.join("src").join("lib.rs"), content)
        .context("Failed to write src/lib.rs")?;

    Ok(())
}

/// Returns the embedded application source for a template.
fn template_lib_source(template: &str) -> Result<&'static str> {
    match template {
        "minimal-3d" => Ok(MINIMAL_3D_TEMPLATE),
        "all-in-one" => Ok(ALL_IN_ONE_TEMPLATE),
        "minimal-2d" => Ok(MINIMAL_2D_TEMPLATE),
        other => bail!(
            "Unknown template '{other}'. Available templates: minimal-3d, all-in-one, minimal-2d"
        ),
    }
}

fn main_rs(config: &ProjectConfig) -> String {
    let lib_name = naming::lib_name(&naming::cargo_package_name(&config.project_name));

    format!(
        r#"fn main() {{
    // Desktop entry point - `run()` is generated by `#[ignit::main]`.
    {lib_name}::run();
}}
"#,
    )
}

fn generate_main_rs(project_dir: &Path, config: &ProjectConfig) -> Result<()> {
    fs::write(project_dir.join("src").join("main.rs"), main_rs(config))
        .context("Failed to write src/main.rs")?;

    Ok(())
}

fn escape_toml_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            ch if ch.is_control() => escaped.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => escaped.push(ch),
        }
    }
    escaped
}

// The canonical template sources are workspace examples. Copies live under
// `src/template/app` so the published CLI crate is self-contained;
// `.ci/test-templates.sh` checks that the copies stay in sync.
const MINIMAL_3D_TEMPLATE: &str = include_str!("../template/app/minimal-3d.rs");

const ALL_IN_ONE_TEMPLATE: &str = include_str!("../template/app/all-in-one.rs");

const ALL_IN_ONE_SCENE: &[u8] = include_bytes!("../template/app/procgeo_demo.ron");

const ALL_IN_ONE_HELMET: &[u8] = include_bytes!("../template/app/DamagedHelmet.glb");
const ALL_IN_ONE_MARBLE_ALBEDO: &[u8] = include_bytes!("../template/app/marble_albedo.png");
const ALL_IN_ONE_MARBLE_ROUGHNESS: &[u8] = include_bytes!("../template/app/marble_roughness.png");
const ALL_IN_ONE_FOX_SURVEY: &[u8] = include_bytes!("../template/app/Fox-Survey.glb");
const ALL_IN_ONE_FOX_WALK: &[u8] = include_bytes!("../template/app/Fox-Walk.glb");
const ALL_IN_ONE_FOX_RUN: &[u8] = include_bytes!("../template/app/Fox-Run.glb");
const ALL_IN_ONE_CREDITS: &str = include_str!("../template/app/CREDITS.md");
const ALL_IN_ONE_DDS: &[u8] = include_bytes!("../template/app/ignit-bc1.dds");
const ALL_IN_ONE_AUDIO_AMBIENCE: &[u8] = include_bytes!("../template/app/room_ambience.wav");
const ALL_IN_ONE_AUDIO_CHIME: &[u8] = include_bytes!("../template/app/room_enter.wav");
const ALL_IN_ONE_AUDIO_PING: &[u8] = include_bytes!("../template/app/hrtf_ping.wav");
const ALL_IN_ONE_AUDIO_CREDITS: &str = include_str!("../template/app/audio-CREDITS.md");

const ALL_IN_ONE_CUSTOM_SHADER: &str =
    include_str!("../template/app/all-in-one-custom-shader.wgsl");

const MINIMAL_2D_TEMPLATE: &str = include_str!("../template/app/minimal-2d.rs");

#[cfg(test)]
mod tests {
    use super::*;

    fn project_config(engine_source: EngineSource) -> ProjectConfig {
        ProjectConfig {
            project_name: "demo".to_string(),
            package_name: "com.example.demo".to_string(),
            template: "minimal-3d".to_string(),
            generate_android: false,
            generate_ios: false,
            engine_source,
        }
    }

    #[test]
    fn crates_io_uses_the_cli_version() {
        let content = cargo_toml(&project_config(EngineSource::CratesIo));

        assert!(content.contains(&format!("ignit = \"{}\"", env!("CARGO_PKG_VERSION"))));
        assert!(!content.contains("[patch.crates-io]"));
    }

    #[test]
    fn templates_enable_their_physics_backend() {
        let mut all_in_one = project_config(EngineSource::Path("/tmp/Ignit".to_string()));
        all_in_one.template = "all-in-one".to_string();
        let content = cargo_toml(&all_in_one);
        assert!(content.contains(r#"features = ["physics3d"]"#));

        let mut minimal_2d = project_config(EngineSource::Path("/tmp/Ignit".to_string()));
        minimal_2d.template = "minimal-2d".to_string();
        let content = cargo_toml(&minimal_2d);
        assert!(content.contains(r#"features = ["physics2d"]"#));

        let minimal = cargo_toml(&project_config(EngineSource::Path(
            "/tmp/Ignit".to_string(),
        )));
        assert!(!minimal.contains("physics2d"));
        assert!(!minimal.contains("physics3d"));
    }

    #[test]
    fn git_and_local_sources_are_rendered() {
        let git = cargo_toml(&project_config(EngineSource::Git {
            repo: "https://example.com/Ignit.git".to_string(),
            branch: "dev".to_string(),
        }));
        assert!(git.contains("git = \"https://example.com/Ignit.git\""));
        assert!(git.contains("branch = \"dev\""));

        let local = cargo_toml(&project_config(EngineSource::Path(
            "/tmp/Ignit".to_string(),
        )));
        assert!(local.contains("path = \"/tmp/Ignit/Crates/ignit\""));
    }

    #[test]
    fn names_with_spaces_generate_valid_identifiers() {
        let mut config = project_config(EngineSource::Path("/tmp/Ignit".to_string()));
        config.project_name = "My Game".to_string();
        config.package_name = "com.example.my_game".to_string();

        let cargo = cargo_toml(&config);
        assert!(cargo.contains("[package]\nname = \"My-Game\""));
        assert!(cargo.contains("name = \"My-Game_desktop\""));
        assert!(cargo.contains("[lib]\nname = \"my_game\""));
        assert!(main_rs(&config).contains("my_game::run();"));
    }

    #[test]
    fn app_name_is_toml_escaped_without_touching_spaces() {
        assert_eq!(escape_toml_string("My Game"), "My Game");
        assert_eq!(escape_toml_string("My \"Game\""), "My \\\"Game\\\"");
    }
}
