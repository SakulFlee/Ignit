use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Blender LTS line used when `[assets] blender_version` is not set.
pub const DEFAULT_BLENDER_VERSION: &str = "4.5";

const DOWNLOAD_BASE: &str = "https://download.blender.org/release";

#[derive(Debug, Clone)]
pub struct BlenderInstall {
    pub executable: PathBuf,
    pub version: String,
}

/// Inputs that influence which Blender installation is selected.
#[derive(Debug, Clone, Default)]
pub struct BlenderRequest {
    /// `--blender` value. Always wins.
    pub explicit: Option<PathBuf>,
    /// `[assets] blender_path` from `Ignit.toml`.
    pub configured: Option<PathBuf>,
    /// `--blender-version` or `[assets] blender_version`.
    pub version: Option<String>,
}

/// Finds an existing Blender or installs the requested LTS build.
///
/// `allow_install` is false for non-interactive runs unless the caller opted in
/// through `IGNIT_BLENDER_AUTO_INSTALL=1`.
pub fn ensure_blender(request: &BlenderRequest, allow_install: bool) -> Result<BlenderInstall> {
    if let Some(explicit) = &request.explicit {
        return validate_executable(explicit)
            .with_context(|| format!("Failed to use Blender at {}", explicit.display()));
    }

    if let Ok(value) = std::env::var("BLENDER")
        && !value.trim().is_empty()
    {
        let path = PathBuf::from(value);
        return validate_executable(&path)
            .with_context(|| format!("Failed to use BLENDER={}", path.display()));
    }

    if let Some(configured) = &request.configured {
        return validate_executable(configured).with_context(|| {
            format!(
                "Failed to use [assets] blender_path={}",
                configured.display()
            )
        });
    }

    let requested = request
        .version
        .as_deref()
        .unwrap_or(DEFAULT_BLENDER_VERSION);

    if let Some(install) = find_managed(requested)? {
        return Ok(install);
    }

    if let Some(install) = find_on_path() {
        warn_about_version(&install.version, requested);
        return Ok(install);
    }

    if !allow_install {
        bail!(
            "Blender is required to convert assets, but it was not found.\n\
             Install Blender {}, set BLENDER to an existing executable, or run \
             `ignit convert` in an interactive terminal to download it.\n\
             Set IGNIT_BLENDER_AUTO_INSTALL=1 to allow non-interactive downloads.",
            requested
        );
    }

    if std::io::stdin().is_terminal() {
        let proceed = inquire::Confirm::new(&format!(
            "Blender {requested} is needed to convert assets. Download it into the Ignit cache now?"
        ))
        .with_default(true)
        .prompt()?;
        if !proceed {
            bail!("Asset conversion cancelled because Blender is not installed.");
        }
    }

    install_managed(requested)
}

/// Returns the managed cache directory for a Blender version.
pub fn blender_cache_dir() -> Result<PathBuf> {
    Ok(crate::tooling::ignit_cache_dir()?.join("blender"))
}

fn find_managed(requested: &str) -> Result<Option<BlenderInstall>> {
    let root = blender_cache_dir()?;
    let Ok(entries) = fs::read_dir(&root) else {
        return Ok(None);
    };

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if version_matches(name, requested) {
            candidates.push(path);
        }
    }

    candidates.sort_by(|left, right| {
        let left = left
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let right = right
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        version_key(right).cmp(&version_key(left))
    });

    for candidate in candidates {
        if let Some(executable) = installed_executable(&candidate)?
            && let Ok(install) = validate_executable(&executable)
        {
            return Ok(Some(install));
        }
    }

    Ok(None)
}

fn find_on_path() -> Option<BlenderInstall> {
    let executable = if cfg!(windows) {
        PathBuf::from("blender.exe")
    } else {
        PathBuf::from("blender")
    };

    validate_executable(&executable).ok()
}

fn validate_executable(executable: &Path) -> Result<BlenderInstall> {
    let output = Command::new(executable)
        .arg("--version")
        .output()
        .with_context(|| format!("Failed to run {}", executable.display()))?;

    if !output.status.success() {
        bail!(
            "{} --version failed with {}",
            executable.display(),
            output.status
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let version = parse_version(&stdout).with_context(|| {
        format!(
            "Could not parse a Blender version from {} --version",
            executable.display()
        )
    })?;

    Ok(BlenderInstall {
        executable: executable.to_path_buf(),
        version,
    })
}

fn parse_version(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Blender ")?;
        let version = rest.split_whitespace().next()?;
        version
            .chars()
            .next()?
            .is_ascii_digit()
            .then(|| version.to_string())
    })
}

fn warn_about_version(actual: &str, requested: &str) {
    if !version_matches(actual, requested) {
        println!(
            "Warning: using Blender {actual}, but the project requests {requested}. \
             Set [assets] blender_version or --blender to choose an exact build."
        );
    }
}

fn version_matches(actual: &str, requested: &str) -> bool {
    actual == requested || actual.starts_with(&format!("{requested}."))
}

fn version_key(version: &str) -> (u32, u32, u32) {
    let mut parts = version
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn install_managed(requested: &str) -> Result<BlenderInstall> {
    if cfg!(target_os = "linux") && crate::tooling::is_nixos() {
        bail!(
            "The managed Blender build is a generic Linux binary and does not run on NixOS \
             without nix-ld. Install Blender through Nix, set BLENDER, or run the conversion \
             in a container."
        );
    }

    let resolved = resolve_download(requested)?;
    let cache_root = blender_cache_dir()?;
    let install_dir = cache_root.join(&resolved.version);

    if let Some(executable) = installed_executable(&install_dir)? {
        return validate_executable(&executable);
    }

    fs::create_dir_all(&cache_root)
        .with_context(|| format!("Failed to create {}", cache_root.display()))?;

    println!(
        "Downloading Blender {} ({})...",
        resolved.version, resolved.filename
    );
    println!("  {}", resolved.url);

    let temp_root = unique_temp_dir(&cache_root)?;
    let archive_path = temp_root.join(&resolved.filename);

    let result = (|| -> Result<BlenderInstall> {
        crate::tooling::download_with_progress(
            &resolved.url,
            &archive_path,
            "Downloading Blender",
        )?;
        verify_checksum(&archive_path, &resolved)?;
        extract_archive(&archive_path, &resolved.kind, &temp_root)?;

        let executable = find_executable(&temp_root)
            .context("Could not find the Blender executable in the downloaded archive")?;
        let relative = executable
            .strip_prefix(&temp_root)
            .context("Blender executable is outside the extraction directory")?
            .to_path_buf();

        fs::write(
            temp_root.join(".ignit-executable"),
            relative.to_string_lossy().as_bytes(),
        )
        .context("Failed to write Blender executable marker")?;

        if install_dir.exists() {
            fs::remove_dir_all(&install_dir)
                .with_context(|| format!("Failed to replace {}", install_dir.display()))?;
        }
        fs::rename(&temp_root, &install_dir)
            .with_context(|| format!("Failed to move Blender into {}", install_dir.display()))?;

        let executable = install_dir.join(relative);
        let install = validate_executable(&executable)?;
        println!(
            "Installed Blender {} at {}",
            install.version,
            install.executable.display()
        );
        Ok(install)
    })();

    fs::remove_dir_all(&temp_root).ok();

    result
}

#[derive(Debug, Clone, Copy)]
enum ArchiveKind {
    TarXz,
    Zip,
    Dmg,
}

struct ResolvedDownload {
    version: String,
    filename: String,
    url: String,
    checksum_url: String,
    kind: ArchiveKind,
}

fn resolve_download(requested: &str) -> Result<ResolvedDownload> {
    let (platform, extension, kind) = platform_archive()?;
    let version = resolve_patch_version(requested, platform, extension)
        .with_context(|| format!("Failed to resolve a Blender {requested} download"))?;

    let filename = format!("blender-{version}-{platform}.{extension}");
    let base = format!("{DOWNLOAD_BASE}/Blender{}/", version_family(&version));

    Ok(ResolvedDownload {
        checksum_url: format!("{base}blender-{version}.sha256"),
        url: format!("{base}{filename}"),
        version,
        filename,
        kind,
    })
}

fn version_family(version: &str) -> String {
    let mut parts = version.split('.');
    format!(
        "{}.{}",
        parts.next().unwrap_or("0"),
        parts.next().unwrap_or("0")
    )
}

fn platform_archive() -> Result<(&'static str, &'static str, ArchiveKind)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok(("linux-x64", "tar.xz", ArchiveKind::TarXz)),
        ("linux", "aarch64") => bail!(
            "Blender does not publish official Linux ARM64 builds. Install Blender through \
             your package manager and set BLENDER or [assets] blender_path."
        ),
        ("windows", "x86_64") => Ok(("windows-x64", "zip", ArchiveKind::Zip)),
        ("windows", "aarch64") => Ok(("windows-arm64", "zip", ArchiveKind::Zip)),
        ("macos", "x86_64") => Ok(("macos-x64", "dmg", ArchiveKind::Dmg)),
        ("macos", "aarch64") => Ok(("macos-arm64", "dmg", ArchiveKind::Dmg)),
        (os, arch) => bail!("Unsupported platform for managed Blender downloads: {os}/{arch}"),
    }
}

fn resolve_patch_version(requested: &str, platform: &str, extension: &str) -> Result<String> {
    crate::tooling::ensure_rustls_provider();
    if requested.split('.').count() >= 3 {
        return Ok(requested.to_string());
    }

    let family = if requested == "latest" || requested == "latest-lts" {
        DEFAULT_BLENDER_VERSION
    } else {
        requested
    };

    let url = format!("{DOWNLOAD_BASE}/Blender{family}/");
    let mut response = ureq::get(&url)
        .call()
        .with_context(|| format!("Failed to fetch {url}"))?;
    let listing = response
        .body_mut()
        .read_to_string()
        .with_context(|| format!("Failed to read {url}"))?;

    let prefix = format!("blender-{family}.");
    let suffix = format!("-{platform}.{extension}");
    let mut patches = Vec::new();

    for token in listing.split(|character: char| {
        character == '"'
            || character == '\''
            || character == '<'
            || character == '>'
            || character.is_whitespace()
    }) {
        let name = token.rsplit('/').next().unwrap_or(token);
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some(rest) = rest.strip_suffix(&suffix) else {
            continue;
        };
        if let Ok(patch) = rest.parse::<u32>() {
            patches.push((patch, rest.to_string()));
        }
    }

    let (_, patch) = patches
        .into_iter()
        .max_by_key(|(patch, _)| *patch)
        .with_context(|| format!("No Blender download found for {family} on {platform}"))?;

    Ok(format!("{family}.{patch}"))
}

fn verify_checksum(archive: &Path, download: &ResolvedDownload) -> Result<()> {
    crate::tooling::ensure_rustls_provider();
    let mut response = ureq::get(&download.checksum_url)
        .call()
        .with_context(|| format!("Failed to fetch {}", download.checksum_url))?;
    let checksum_text = response
        .body_mut()
        .read_to_string()
        .with_context(|| format!("Failed to read {}", download.checksum_url))?;

    let expected = checksum_text
        .lines()
        .find_map(|line| {
            let mut parts = line.split_whitespace();
            let hash = parts.next()?;
            let name = parts.next().unwrap_or_default().trim_start_matches('*');
            (name == download.filename || name.is_empty()).then(|| hash.to_ascii_lowercase())
        })
        .with_context(|| {
            format!(
                "No checksum for {} in {}",
                download.filename, download.checksum_url
            )
        })?;

    let mut file =
        fs::File::open(archive).with_context(|| format!("Failed to open {}", archive.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();

    if actual != expected {
        bail!(
            "Checksum mismatch for {}: expected {expected}, got {actual}",
            download.filename
        );
    }

    Ok(())
}

fn extract_archive(archive: &Path, kind: &ArchiveKind, destination: &Path) -> Result<()> {
    match kind {
        ArchiveKind::TarXz => extract_tar_xz(archive, destination),
        ArchiveKind::Zip => extract_zip(archive, destination),
        ArchiveKind::Dmg => extract_dmg(archive, destination),
    }
}

fn extract_tar_xz(archive: &Path, destination: &Path) -> Result<()> {
    let file =
        fs::File::open(archive).with_context(|| format!("Failed to open {}", archive.display()))?;
    let decoder = xz2::read::XzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    tar.unpack(destination)
        .with_context(|| format!("Failed to extract {}", archive.display()))?;
    Ok(())
}

fn extract_zip(archive: &Path, destination: &Path) -> Result<()> {
    let file =
        fs::File::open(archive).with_context(|| format!("Failed to open {}", archive.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Failed to read zip {}", archive.display()))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .with_context(|| format!("Failed to read zip entry {index}"))?;
        let Some(relative) = entry.enclosed_name() else {
            let name = entry
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_default();
            bail!("Zip entry escapes the archive: {name}");
        };
        let output = destination.join(relative);

        if entry.is_dir() {
            fs::create_dir_all(&output)
                .with_context(|| format!("Failed to create {}", output.display()))?;
            continue;
        }

        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create {}", parent.display()))?;
        }
        let mut file = fs::File::create(&output)
            .with_context(|| format!("Failed to create {}", output.display()))?;
        std::io::copy(&mut entry, &mut file)
            .with_context(|| format!("Failed to write {}", output.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output, fs::Permissions::from_mode(0o755)).ok();
        }
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn extract_dmg(archive: &Path, destination: &Path) -> Result<()> {
    let mount = destination.join(".blender-mount");
    fs::create_dir_all(&mount)?;

    let status = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(archive)
        .status()
        .context("Failed to run hdiutil attach")?;
    if !status.success() {
        bail!("hdiutil attach failed for {}", archive.display());
    }

    let app = mount.join("Blender.app");
    let target = destination.join("Blender.app");
    let copy_status = Command::new("ditto")
        .arg(&app)
        .arg(&target)
        .status()
        .context("Failed to run ditto")?;

    let detach_status = Command::new("hdiutil")
        .args(["detach"])
        .arg(&mount)
        .status();
    fs::remove_dir_all(&mount).ok();

    if !copy_status.success() {
        bail!("Failed to copy Blender.app out of {}", archive.display());
    }
    if !detach_status
        .map(|status| status.success())
        .unwrap_or(false)
    {
        bail!("hdiutil detach failed for {}", archive.display());
    }

    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn extract_dmg(_archive: &Path, _destination: &Path) -> Result<()> {
    bail!("DMG extraction is only supported on macOS")
}

fn installed_executable(install_dir: &Path) -> Result<Option<PathBuf>> {
    if !install_dir.is_dir() {
        return Ok(None);
    }

    let marker = install_dir.join(".ignit-executable");
    if let Ok(relative) = fs::read_to_string(&marker) {
        let executable = install_dir.join(relative.trim());
        if executable.is_file() {
            return Ok(Some(executable));
        }
    }

    Ok(find_executable(install_dir))
}

fn find_executable(root: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["blender.exe"]
    } else {
        &["Blender", "blender"]
    };

    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = stack.pop() {
        if depth > 4 {
            continue;
        }
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        let mut subdirectories = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                subdirectories.push(path);
            } else if file_type.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| names.contains(&name))
            {
                return Some(path);
            }
        }
        for subdirectory in subdirectories {
            stack.push((subdirectory, depth + 1));
        }
    }

    None
}

fn unique_temp_dir(root: &Path) -> Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let path = root.join(format!(".tmp-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).with_context(|| format!("Failed to create {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{parse_version, version_matches};

    #[test]
    fn version_parser_handles_blender_banner() {
        let output = "Blender 4.5.17\nbuild date: 2026-11-24\n";
        assert_eq!(parse_version(output).as_deref(), Some("4.5.17"));
    }

    #[test]
    fn requested_minor_matches_any_patch() {
        assert!(version_matches("4.5.17", "4.5"));
        assert!(version_matches("4.5", "4.5"));
        assert!(!version_matches("5.0.0", "4.5"));
    }
}
