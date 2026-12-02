use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Extensions Blender can import for a glTF conversion.
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "blend", "fbx", "obj", "gltf", "glb", "dae", "stl", "ply", "usd", "usda", "usdc", "abc", "x3d",
];

/// Authoring formats that should not be placed in the runtime asset directory.
/// glTF is intentionally absent: finished glTF belongs in `Assets/Models`.
pub const AUTHORING_EXTENSIONS: &[&str] = &[
    "blend", "fbx", "obj", "dae", "stl", "ply", "usd", "usda", "usdc", "abc", "x3d",
];

/// Output container written by the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputFormat {
    /// Single binary `.glb` file.
    #[default]
    Glb,
    /// Single `.gltf` file with embedded buffers and images.
    Gltf,
    /// `.gltf` plus external `.bin` and image files.
    GltfBin,
}

impl OutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Gltf | Self::GltfBin => "gltf",
        }
    }

    pub fn parse(value: &str) -> std::result::Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "glb" => Ok(Self::Glb),
            "gltf" | "gltf-embedded" | "gltf_embedded" => Ok(Self::Gltf),
            "gltf+bin" | "gltf-bin" | "gltf_separate" | "gltf-separate" => Ok(Self::GltfBin),
            other => Err(format!(
                "unknown output format '{other}' (expected glb, gltf, or gltf+bin)"
            )),
        }
    }
}

impl<'de> Deserialize<'de> for OutputFormat {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

/// Blender glTF export options. Defaults keep everything.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BlenderExportOptions {
    pub cameras: bool,
    pub lights: bool,
    pub animations: bool,
    pub apply_modifiers: bool,
}

impl Default for BlenderExportOptions {
    fn default() -> Self {
        Self {
            cameras: true,
            lights: true,
            animations: true,
            apply_modifiers: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct BlenderConfig {
    pub export: BlenderExportOptions,
}

/// Optional `<source>.toml` overrides for one conversion.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct FileConfig {
    pub format: Option<OutputFormat>,
    pub output: Option<PathBuf>,
    pub converter: Option<String>,
    pub blender: BlenderConfig,
}

/// One source file and the glTF output it produces.
#[derive(Debug, Clone)]
pub struct ConversionJob {
    pub source: PathBuf,
    pub config_path: Option<PathBuf>,
    pub output: PathBuf,
    pub format: OutputFormat,
    pub options: BlenderExportOptions,
}

impl ConversionJob {
    pub fn is_stale(&self) -> bool {
        if validate_output(&self.output, self.format).is_err() {
            return true;
        }

        let Some(output_time) = modified(&self.output) else {
            return true;
        };

        if modified(&self.source).is_some_and(|source_time| source_time > output_time) {
            return true;
        }

        if let Some(config) = &self.config_path
            && modified(config).is_some_and(|config_time| config_time > output_time)
        {
            return true;
        }

        false
    }
}

/// Discovers every supported file below `sources_dir` and maps it to an output
/// below `models_dir`.
///
/// Unsupported files fail unless `ignore_unsupported` is set, because placing a
/// file in `Assets/Sources` is an explicit request to convert it.
pub fn discover_jobs(
    project_root: &Path,
    sources_dir: &Path,
    models_dir: &Path,
    ignore_unsupported: bool,
) -> Result<Vec<ConversionJob>> {
    if !sources_dir.exists() {
        return Ok(Vec::new());
    }

    let mut files = Vec::new();
    collect_files(sources_dir, &mut files)?;
    files.sort();

    let mut jobs = Vec::new();
    let mut outputs: HashMap<PathBuf, PathBuf> = HashMap::new();

    for source in files {
        match job_for_source(project_root, &source, models_dir) {
            Ok(Some(job)) => {
                if let Some(previous) = outputs.insert(job.output.clone(), job.source.clone()) {
                    bail!(
                        "Both '{}' and '{}' would write to '{}'. Set `output` in one of their .toml files.",
                        previous.display(),
                        job.source.display(),
                        job.output.display()
                    );
                }
                jobs.push(job);
            }
            Ok(None) => {}
            Err(error) if ignore_unsupported => {
                println!("Skipping {}: {error}", source.display());
            }
            Err(error) => return Err(error),
        }
    }

    Ok(jobs)
}

/// Builds the job for a single source path. A non-existent path is an error.
pub fn job_for_path(
    project_root: &Path,
    source: &Path,
    models_dir: &Path,
) -> Result<ConversionJob> {
    job_for_source(project_root, source, models_dir)?
        .ok_or_else(|| anyhow::anyhow!("'{}' is not a supported asset", source.display()))
}

fn job_for_source(
    project_root: &Path,
    source: &Path,
    models_dir: &Path,
) -> Result<Option<ConversionJob>> {
    if is_ignored(source) {
        return Ok(None);
    }

    let extension = source
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase());

    let Some(extension) = extension else {
        return Ok(None);
    };

    if extension == "toml" {
        return Ok(None);
    }

    if !SUPPORTED_EXTENSIONS.contains(&extension.as_str()) {
        bail!(
            "unsupported asset type '.{extension}' in {}. Supported inputs: {}",
            source.display(),
            SUPPORTED_EXTENSIONS
                .iter()
                .map(|ext| format!(".{ext}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    let config_path = config_path_for(source);
    let file_config = if config_path.is_file() {
        let content = fs::read_to_string(&config_path)
            .with_context(|| format!("Failed to read {}", config_path.display()))?;
        let parsed: FileConfig = toml::from_str(&content)
            .with_context(|| format!("Failed to parse {}", config_path.display()))?;
        Some(parsed)
    } else {
        None
    };

    let file_config = file_config.unwrap_or_default();
    let format = file_config.format.unwrap_or_default();

    let output = match file_config.output {
        Some(output) if output.is_absolute() => output,
        Some(output) => {
            if output
                .components()
                .any(|component| matches!(component, Component::ParentDir))
            {
                bail!(
                    "Output path for {} escapes Assets/: {}",
                    source.display(),
                    output.display()
                );
            }
            project_root.join("Assets").join(output)
        }
        None => {
            let stem = source
                .file_stem()
                .context("asset path has no file stem")?
                .to_string_lossy();
            models_dir.join(format!("{stem}.{}", format.extension()))
        }
    };

    let converter = file_config
        .converter
        .unwrap_or_else(|| "blender".to_string());
    if converter != "blender" {
        bail!(
            "Unknown converter '{converter}' for {}. Only 'blender' is supported.",
            source.display()
        );
    }

    Ok(Some(ConversionJob {
        source: source.to_path_buf(),
        config_path: config_path.is_file().then_some(config_path),
        output,
        format,
        options: file_config.blender.export,
    }))
}

fn config_path_for(source: &Path) -> PathBuf {
    let mut name = source
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".toml");
    source.with_file_name(name)
}

fn is_ignored(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };

    name.starts_with('.')
        || name.ends_with('~')
        || name.ends_with(".blend1")
        || name.ends_with(".blend2")
        || name.eq_ignore_ascii_case("Thumbs.db")
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("Failed to read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            collect_files(&path, files)?;
        } else if file_type.is_file() {
            files.push(path);
        }
    }

    Ok(())
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// Validates a generated glTF output.
pub fn validate_output(path: &Path, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Glb => validate_glb(path),
        OutputFormat::Gltf | OutputFormat::GltfBin => validate_gltf(path, format),
    }
}

fn validate_glb(path: &Path) -> Result<()> {
    let mut file =
        fs::File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let length = file
        .metadata()
        .with_context(|| format!("Failed to stat {}", path.display()))?
        .len();

    if length < 12 {
        bail!("{} is too small to be a GLB file", path.display());
    }

    let mut header = [0u8; 12];
    use std::io::Read;
    file.read_exact(&mut header)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    if &header[0..4] != b"glTF" {
        bail!("{} is not a GLB file (bad magic)", path.display());
    }

    let version = u32::from_le_bytes(header[4..8].try_into().expect("u32 header"));
    if version != 2 {
        bail!("{} uses GLB version {version}, expected 2", path.display());
    }

    let declared = u32::from_le_bytes(header[8..12].try_into().expect("u32 header")) as u64;
    if declared != length {
        bail!(
            "{} declares {declared} bytes but is {length} bytes",
            path.display()
        );
    }

    Ok(())
}

fn validate_gltf(path: &Path, format: OutputFormat) -> Result<()> {
    let content =
        fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&content)
        .with_context(|| format!("{} is not valid glTF JSON", path.display()))?;

    let version = json
        .get("asset")
        .and_then(|asset| asset.get("version"))
        .and_then(|version| version.as_str())
        .unwrap_or_default();

    if !version.starts_with("2") {
        bail!(
            "{} declares glTF version '{}', expected 2.x",
            path.display(),
            version
        );
    }

    if format == OutputFormat::GltfBin {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        for key in ["buffers", "images"] {
            let Some(entries) = json.get(key).and_then(|entries| entries.as_array()) else {
                continue;
            };
            for entry in entries {
                let Some(uri) = entry.get("uri").and_then(|uri| uri.as_str()) else {
                    continue;
                };
                if uri.starts_with("data:") {
                    continue;
                }
                let relative = local_uri_path(uri)?;
                let referenced = parent.join(relative);
                if !referenced.is_file() {
                    bail!(
                        "{} references missing file '{}'",
                        path.display(),
                        referenced.display()
                    );
                }
            }
        }
    }

    Ok(())
}

fn local_uri_path(uri: &str) -> Result<PathBuf> {
    if uri.starts_with("http://") || uri.starts_with("https://") {
        bail!("remote glTF URIs are not supported: {uri}");
    }

    let path = PathBuf::from(uri);
    if path.is_absolute() {
        bail!("absolute glTF URIs are not supported: {uri}");
    }

    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("glTF URI escapes its directory: {uri}");
    }

    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{
        OutputFormat, SUPPORTED_EXTENSIONS, config_path_for, discover_jobs, job_for_path,
        validate_glb,
    };
    use std::fs;
    use std::path::Path;

    #[test]
    fn output_format_accepts_documented_names() {
        assert_eq!(OutputFormat::parse("glb"), Ok(OutputFormat::Glb));
        assert_eq!(OutputFormat::parse("gltf"), Ok(OutputFormat::Gltf));
        assert_eq!(OutputFormat::parse("gltf+bin"), Ok(OutputFormat::GltfBin));
        assert!(OutputFormat::parse("png").is_err());
    }

    #[test]
    fn config_path_appends_toml_to_the_full_file_name() {
        assert_eq!(
            config_path_for(Path::new("Helmet.blend")),
            Path::new("Helmet.blend.toml")
        );
    }

    #[test]
    fn supported_extensions_include_all_blender_importers() {
        for extension in [
            "blend", "fbx", "obj", "gltf", "glb", "dae", "stl", "ply", "usd", "abc",
        ] {
            assert!(SUPPORTED_EXTENSIONS.contains(&extension));
        }
    }

    #[test]
    fn discovery_uses_default_output_and_per_file_overrides() {
        let project = temp_dir("discovery");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();

        let helmet = sources.join("Helmet.blend");
        fs::write(&helmet, b"blend").unwrap();
        fs::write(sources.join("Helmet.blend.toml"), "format = \"gltf+bin\"\n").unwrap();

        let crate_file = sources.join("Crate.fbx");
        fs::write(&crate_file, b"fbx").unwrap();
        fs::write(
            sources.join("Crate.fbx.toml"),
            "output = \"Models/Custom/Crate.glb\"\n",
        )
        .unwrap();

        let jobs = discover_jobs(&project, &sources, &models, false).unwrap();
        assert_eq!(jobs.len(), 2);

        let helmet_job = jobs.iter().find(|job| job.source == helmet).unwrap();
        assert_eq!(helmet_job.format, OutputFormat::GltfBin);
        assert_eq!(helmet_job.output, models.join("Helmet.gltf"));

        let crate_job = jobs.iter().find(|job| job.source == crate_file).unwrap();
        assert_eq!(
            crate_job.output,
            project.join("Assets/Models/Custom/Crate.glb")
        );

        fs::remove_dir_all(&project).ok();
    }

    #[test]
    fn unsupported_files_fail_by_default() {
        let project = temp_dir("unsupported");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();
        fs::write(sources.join("notes.txt"), b"hello").unwrap();

        assert!(discover_jobs(&project, &sources, &models, false).is_err());
        assert!(
            discover_jobs(&project, &sources, &models, true)
                .unwrap()
                .is_empty()
        );

        fs::remove_dir_all(&project).ok();
    }

    #[test]
    fn single_path_job_uses_the_configured_format() {
        let project = temp_dir("single");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();
        let source = sources.join("Crate.obj");
        fs::write(&source, b"obj").unwrap();

        let job = job_for_path(&project, &source, &models).unwrap();
        assert_eq!(job.format, OutputFormat::Glb);
        assert_eq!(job.output, models.join("Crate.glb"));

        fs::remove_dir_all(&project).ok();
    }

    #[test]
    fn output_override_cannot_escape_assets() {
        let project = temp_dir("escape");
        let sources = project.join("Assets/Sources");
        let models = project.join("Assets/Models");
        fs::create_dir_all(&sources).unwrap();
        let source = sources.join("Crate.obj");
        fs::write(&source, b"obj").unwrap();
        fs::write(
            sources.join("Crate.obj.toml"),
            "output = \"../../outside.glb\"\n",
        )
        .unwrap();

        assert!(job_for_path(&project, &source, &models).is_err());

        fs::remove_dir_all(&project).ok();
    }

    #[test]
    fn glb_validation_rejects_wrong_magic() {
        let path = temp_file("bad.glb");
        std::fs::write(&path, b"not a glb").unwrap();
        assert!(validate_glb(&path).is_err());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn glb_validation_accepts_a_minimal_header() {
        let path = temp_file("minimal.glb");
        let mut bytes = Vec::from(*b"glTF");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&12u32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        validate_glb(&path).unwrap();
        std::fs::remove_file(&path).ok();
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ignit-job-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn temp_file(name: &str) -> std::path::PathBuf {
        temp_dir("file").join(name)
    }
}
