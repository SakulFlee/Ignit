use anyhow::{Context, Result, bail};
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::blender::{BlenderRequest, ensure_blender};
use super::job::{self, ConversionJob};

const EXPORTER_SCRIPT: &str = include_str!("blender_gltf_export.py");

#[derive(Debug, Default)]
pub struct ConvertOptions {
    /// Re-convert even when the output is newer than the input.
    pub all: bool,
    /// Report stale assets and exit non-zero without converting.
    pub check: bool,
    /// Print what would run without invoking Blender.
    pub dry_run: bool,
    /// Skip unsupported files instead of failing.
    pub ignore_unsupported: bool,
    /// Explicit Blender executable.
    pub blender: Option<PathBuf>,
    /// Explicit Blender version.
    pub blender_version: Option<String>,
    /// Optional source files or directories. Defaults to `Assets/Sources`.
    pub paths: Vec<PathBuf>,
}

pub fn run(options: ConvertOptions) -> Result<()> {
    let project_root = crate::config::find_project_root()?;
    let assets_config = crate::config::load_assets_config()?;

    let sources_dir = resolve_dir(
        &project_root,
        assets_config.sources_dir(),
        super::SOURCES_DIR,
    );
    let models_dir = resolve_dir(&project_root, assets_config.models_dir(), super::MODELS_DIR);
    super::warn_about_sources_in_models(&models_dir);

    let jobs = collect_jobs(&project_root, &sources_dir, &models_dir, &options)?;

    if jobs.is_empty() {
        println!("No conversion inputs found in {}.", sources_dir.display());
        return Ok(());
    }

    let mut stale = Vec::new();
    for job in jobs {
        if options.all || job.is_stale() {
            stale.push(job);
        }
    }

    if options.check {
        if stale.is_empty() {
            println!("All assets are up to date.");
            return Ok(());
        }
        for job in &stale {
            println!(
                "Stale: {} -> {}",
                relative_display(&project_root, &job.source),
                relative_display(&project_root, &job.output)
            );
        }
        bail!(
            "{} asset(s) need conversion. Run `ignit convert`.",
            stale.len()
        );
    }

    if stale.is_empty() {
        println!("All assets are up to date.");
        return Ok(());
    }

    if options.dry_run {
        for job in &stale {
            println!(
                "Would convert {} -> {} ({})",
                relative_display(&project_root, &job.source),
                relative_display(&project_root, &job.output),
                format_name(job)
            );
        }
        return Ok(());
    }

    let request = BlenderRequest {
        explicit: options.blender,
        configured: assets_config.blender_path().map(|path| {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                project_root.join(path)
            }
        }),
        version: options
            .blender_version
            .or_else(|| assets_config.blender_version().map(str::to_string)),
    };

    let interactive = std::io::stdin().is_terminal();
    let allow_install =
        interactive || std::env::var("IGNIT_BLENDER_AUTO_INSTALL").as_deref() == Ok("1");
    let install = ensure_blender(&request, allow_install)?;

    let work_root = project_root.join("target").join("ignit-assets");
    let script_path = work_root.join("blender_gltf_export.py");
    fs::create_dir_all(&work_root)
        .with_context(|| format!("Failed to create {}", work_root.display()))?;
    fs::write(&script_path, EXPORTER_SCRIPT)
        .with_context(|| format!("Failed to write {}", script_path.display()))?;

    let mut failures = 0;
    for job in &stale {
        println!(
            "Converting {} -> {}",
            relative_display(&project_root, &job.source),
            relative_display(&project_root, &job.output)
        );
        match convert_job(&project_root, job, &install.executable, &script_path) {
            Ok(()) => println!("  done"),
            Err(error) => {
                failures += 1;
                eprintln!("  failed: {error:#}");
            }
        }
    }

    if failures > 0 {
        bail!("{failures} asset conversion(s) failed");
    }

    println!("Converted {} asset(s).", stale.len());
    Ok(())
}

/// Converts stale assets before a CLI build or run.
///
/// This is intentionally a no-op when `Assets/Sources` does not exist or every
/// output is current, so projects without conversion inputs never need Blender.
pub fn ensure_converted() -> Result<()> {
    if std::env::var("IGNIT_SKIP_ASSET_CONVERSION").as_deref() == Ok("1") {
        return Ok(());
    }

    let project_root = crate::config::find_project_root()?;
    let assets_config = crate::config::load_assets_config()?;
    let sources_dir = resolve_dir(
        &project_root,
        assets_config.sources_dir(),
        super::SOURCES_DIR,
    );
    let models_dir = resolve_dir(&project_root, assets_config.models_dir(), super::MODELS_DIR);
    super::warn_about_sources_in_models(&models_dir);

    if !sources_dir.exists() {
        return Ok(());
    }

    let jobs = job::discover_jobs(&project_root, &sources_dir, &models_dir, false)?;
    let stale: Vec<_> = jobs.into_iter().filter(ConversionJob::is_stale).collect();
    if stale.is_empty() {
        return Ok(());
    }

    println!(
        "{} asset(s) in {} need conversion.",
        stale.len(),
        relative_display(&project_root, &sources_dir)
    );

    run(ConvertOptions {
        all: false,
        check: false,
        dry_run: false,
        ignore_unsupported: false,
        blender: None,
        blender_version: assets_config.blender_version().map(str::to_string),
        paths: Vec::new(),
    })
}

fn collect_jobs(
    project_root: &Path,
    sources_dir: &Path,
    models_dir: &Path,
    options: &ConvertOptions,
) -> Result<Vec<ConversionJob>> {
    if options.paths.is_empty() {
        return job::discover_jobs(
            project_root,
            sources_dir,
            models_dir,
            options.ignore_unsupported,
        );
    }

    let mut jobs = Vec::new();
    for path in &options.paths {
        let path = if path.is_absolute() {
            path.clone()
        } else {
            std::env::current_dir()?.join(path)
        };

        if path.is_dir() {
            jobs.extend(job::discover_jobs(
                project_root,
                &path,
                models_dir,
                options.ignore_unsupported,
            )?);
        } else if path.is_file() {
            jobs.push(job::job_for_path(project_root, &path, models_dir)?);
        } else {
            bail!("Asset path does not exist: {}", path.display());
        }
    }

    Ok(jobs)
}

fn convert_job(
    project_root: &Path,
    job: &ConversionJob,
    blender: &Path,
    script_path: &Path,
) -> Result<()> {
    let stem = job
        .source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "asset".to_string());
    let work_dir = project_root
        .join("target")
        .join("ignit-assets")
        .join("work")
        .join(format!("{stem}-{}", std::process::id()));
    fs::remove_dir_all(&work_dir).ok();
    fs::create_dir_all(&work_dir)
        .with_context(|| format!("Failed to create {}", work_dir.display()))?;

    let output_name = job
        .output
        .file_name()
        .context("conversion output has no file name")?;
    let temp_dir = work_dir.join("out");
    fs::create_dir_all(&temp_dir)
        .with_context(|| format!("Failed to create {}", temp_dir.display()))?;
    let temp_output = temp_dir.join(output_name);
    let result_path = work_dir.join("result.json");
    let spec_path = work_dir.join("job.json");

    let spec = serde_json::json!({
        "input": job.source,
        "output": temp_output,
        "format": format_name(job),
        "result": result_path,
        "options": {
            "cameras": job.options.cameras,
            "lights": job.options.lights,
            "animations": job.options.animations,
            "apply_modifiers": job.options.apply_modifiers,
        }
    });

    fs::write(&spec_path, serde_json::to_vec_pretty(&spec)?)
        .with_context(|| format!("Failed to write {}", spec_path.display()))?;

    let output = Command::new(blender)
        .arg("--background")
        .arg("--factory-startup")
        .arg("--python-exit-code")
        .arg("1")
        .arg("--python")
        .arg(script_path)
        .arg("--")
        .arg(&spec_path)
        .current_dir(project_root)
        .output()
        .with_context(|| format!("Failed to run {}", blender.display()))?;

    let log_dir = project_root
        .join("target")
        .join("ignit-assets")
        .join("logs");
    fs::create_dir_all(&log_dir).ok();
    let log_path = log_dir.join(format!("{stem}.log"));
    let mut log = String::new();
    log.push_str("--- stdout ---\n");
    log.push_str(&String::from_utf8_lossy(&output.stdout));
    log.push_str("\n--- stderr ---\n");
    log.push_str(&String::from_utf8_lossy(&output.stderr));
    fs::write(&log_path, log).ok();

    if !output.status.success() {
        print_log_tail(&output.stdout, &output.stderr);
        bail!(
            "Blender exited with {}. Full log: {}",
            output.status,
            log_path.display()
        );
    }

    let result: serde_json::Value = fs::read(&result_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    if result.get("status").and_then(|status| status.as_str()) != Some("ok") {
        let message = result
            .get("message")
            .and_then(|message| message.as_str())
            .unwrap_or("Blender did not report success");
        print_log_tail(&output.stdout, &output.stderr);
        bail!("{message}. Full log: {}", log_path.display());
    }

    validate_temp_output(&temp_output, job)?;
    move_outputs(&temp_output, &job.output, job.format)?;

    fs::remove_dir_all(&work_dir).ok();
    Ok(())
}

fn validate_temp_output(temp_output: &Path, job: &ConversionJob) -> Result<()> {
    job::validate_output(temp_output, job.format)
        .with_context(|| format!("Blender produced an invalid {}", format_name(job)))
}

fn move_outputs(
    temp_output: &Path,
    final_output: &Path,
    format: super::job::OutputFormat,
) -> Result<()> {
    let parent = final_output
        .parent()
        .context("conversion output has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;

    match format {
        super::job::OutputFormat::Glb | super::job::OutputFormat::Gltf => {
            replace_file(temp_output, final_output)
        }
        super::job::OutputFormat::GltfBin => {
            let temp_dir = temp_output
                .parent()
                .context("conversion output has no temporary directory")?;
            move_tree(temp_dir, parent)?;
            Ok(())
        }
    }
}

fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    let temp = destination.with_file_name(format!(
        ".{}.ignit-tmp",
        destination
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default()
    ));
    fs::copy(source, &temp).with_context(|| format!("Failed to copy {}", source.display()))?;
    fs::remove_file(destination).ok();
    fs::rename(&temp, destination)
        .with_context(|| format!("Failed to replace {}", destination.display()))?;
    Ok(())
}

fn move_tree(source: &Path, destination: &Path) -> Result<()> {
    for entry in
        fs::read_dir(source).with_context(|| format!("Failed to read {}", source.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&target)?;
            move_tree(&path, &target)?;
        } else {
            replace_file(&path, &target)?;
        }
    }
    Ok(())
}

fn print_log_tail(stdout: &[u8], stderr: &[u8]) {
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = String::from_utf8_lossy(stdout);
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    let lines: Vec<_> = text.lines().collect();
    let start = lines.len().saturating_sub(20);
    if start < lines.len() {
        eprintln!("--- Blender output ---");
        for line in &lines[start..] {
            eprintln!("{line}");
        }
        eprintln!("----------------------");
    }
}

fn format_name(job: &ConversionJob) -> &'static str {
    match job.format {
        super::job::OutputFormat::Glb => "glb",
        super::job::OutputFormat::Gltf => "gltf",
        super::job::OutputFormat::GltfBin => "gltf+bin",
    }
}

fn resolve_dir(project_root: &Path, configured: Option<&str>, default: &str) -> PathBuf {
    match configured {
        Some(path) => {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                project_root.join(path)
            }
        }
        None => project_root.join(default),
    }
}

fn relative_display(project_root: &Path, path: &Path) -> String {
    path.strip_prefix(project_root)
        .unwrap_or(path)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{convert_job, resolve_dir};
    use crate::assets::job;
    use std::fs;
    use std::path::Path;

    #[test]
    fn relative_asset_dirs_are_project_relative() {
        let root = Path::new("/project");
        assert_eq!(
            resolve_dir(root, Some("Custom/Sources"), "Assets/Sources"),
            root.join("Custom/Sources")
        );
        assert_eq!(
            resolve_dir(root, None, "Assets/Sources"),
            root.join("Assets/Sources")
        );
    }

    #[cfg(unix)]
    #[test]
    fn conversion_runs_blender_and_replaces_the_output_atomically() {
        use std::os::unix::fs::PermissionsExt;

        let project = temp_dir("conversion-success");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();
        fs::create_dir_all(&models).unwrap();

        let source = sources.join("Cube.fbx");
        fs::write(&source, b"fake fbx").unwrap();

        let blender = project.join("fake-blender");
        write_fake_blender(&blender, true);
        fs::set_permissions(&blender, fs::Permissions::from_mode(0o755)).unwrap();

        let job = job::job_for_path(&project, &source, &models).unwrap();
        let script = project.join("exporter.py");
        fs::write(&script, "# ignored by the fake Blender\n").unwrap();

        convert_job(&project, &job, &blender, &script).unwrap();

        let bytes = fs::read(&job.output).unwrap();
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!(bytes.len(), 12);
        assert!(job.output.is_file());

        fs::remove_dir_all(&project).ok();
    }

    #[cfg(unix)]
    #[test]
    fn conversion_reports_blender_failures() {
        use std::os::unix::fs::PermissionsExt;

        let project = temp_dir("conversion-failure");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();
        fs::create_dir_all(&models).unwrap();

        let source = sources.join("Cube.blend");
        fs::write(&source, b"fake blend").unwrap();

        let blender = project.join("fake-blender");
        write_fake_blender(&blender, false);
        fs::set_permissions(&blender, fs::Permissions::from_mode(0o755)).unwrap();

        let job = job::job_for_path(&project, &source, &models).unwrap();
        let script = project.join("exporter.py");
        fs::write(&script, "# ignored by the fake Blender\n").unwrap();

        let error = convert_job(&project, &job, &blender, &script).unwrap_err();
        assert!(error.to_string().contains("Blender exited"));
        assert!(!job.output.exists());

        fs::remove_dir_all(&project).ok();
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ignit-convert-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[cfg(unix)]
    fn write_fake_blender(path: &Path, success: bool) {
        let status = if success { "ok" } else { "error" };
        let exit = if success { 0 } else { 1 };
        let script = format!(
            r#"#!/bin/sh
set -eu
for last in "$@"; do :; done
spec="$last"
out=$(sed -n 's/^[[:space:]]*"output": "\(.*\)",$/\1/p' "$spec" | head -n 1)
mkdir -p "$(dirname "$out")"
printf 'glTF\002\000\000\000\014\000\000\000' > "$out"
printf '{{"status":"{status}"}}\n' > "$(dirname "$spec")/result.json"
exit {exit}
"#
        );
        fs::write(path, script).unwrap();
    }
}
