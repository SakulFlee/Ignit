//! Working-directory-backed backends used on desktop.

use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
};

use crate::{FsError, Storage};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::AssetSource;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::path::Path;

/// Desktop asset source: resolves relative paths against `<cwd>/Assets`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub struct DesktopAssetSource {
    base_dir: PathBuf,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl DesktopAssetSource {
    /// Creates an asset source rooted at `<current working directory>/Assets`.
    pub fn new() -> Self {
        Self::with_base_dir(
            std::env::current_dir()
                .map(|cwd| cwd.join("Assets"))
                .unwrap_or_else(|_| PathBuf::from("Assets")),
        )
    }

    /// Creates a desktop asset source rooted at the given base directory.
    pub fn with_base_dir(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    fn resolve(&self, path: &str) -> PathBuf {
        self.base_dir.join(path)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Default for DesktopAssetSource {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl AssetSource for DesktopAssetSource {
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        fs::read(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn read_to_string(&self, path: &str) -> Result<String, FsError> {
        fs::read_to_string(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn list_dir(&self, dir: &str) -> Result<Vec<String>, FsError> {
        let root = self.resolve(dir);
        let mut out = Vec::new();
        collect_files(&root, &root, &mut out);
        Ok(out)
    }

    fn list_dirs(&self, dir: &str) -> Result<Vec<String>, FsError> {
        let root = self.resolve(dir);
        let mut out = Vec::new();
        collect_dirs(&root, &root, &mut out);
        Ok(out)
    }

    fn path_exists(&self, path: &str) -> bool {
        self.resolve(path).exists()
    }

    fn modified(&self, path: &str) -> Option<std::time::SystemTime> {
        fs::metadata(self.resolve(path))
            .and_then(|metadata| metadata.modified())
            .ok()
    }

    fn can_mutate(&self) -> bool {
        true
    }

    fn create_dir(&self, path: &str) -> Result<(), FsError> {
        fs::create_dir_all(self.resolve(path)).map_err(|error| FsError::from_io(path, error))
    }

    fn remove(&self, path: &str) -> Result<(), FsError> {
        let resolved = self.resolve(path);
        let metadata =
            fs::symlink_metadata(&resolved).map_err(|error| FsError::from_io(path, error))?;
        if metadata.is_dir() {
            fs::remove_dir_all(&resolved).map_err(|error| FsError::from_io(path, error))
        } else {
            fs::remove_file(&resolved).map_err(|error| FsError::from_io(path, error))
        }
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        let destination = self.resolve(to);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| FsError::from_io(to, error))?;
        }
        fs::rename(self.resolve(from), destination).map_err(|error| FsError::from_io(to, error))
    }

    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let destination = self.resolve(path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| FsError::from_io(path, error))?;
        }
        fs::write(&destination, data).map_err(|error| FsError::from_io(path, error))
    }

    fn copy(&self, from: &str, to: &str) -> Result<(), FsError> {
        let source = self.resolve(from);
        let destination = self.resolve(to);
        let metadata =
            fs::symlink_metadata(&source).map_err(|error| FsError::from_io(from, error))?;
        if metadata.is_dir() {
            copy_directory(&source, &destination, to)
        } else {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|error| FsError::from_io(to, error))?;
            }
            fs::copy(&source, &destination)
                .map(|_| ())
                .map_err(|error| FsError::from_io(to, error))
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn copy_directory(source: &Path, destination: &Path, display_path: &str) -> Result<(), FsError> {
    fs::create_dir_all(destination).map_err(|error| FsError::from_io(display_path, error))?;
    let entries = fs::read_dir(source).map_err(|error| FsError::from_io(display_path, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| FsError::from_io(display_path, error))?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        if source_path.is_dir() {
            copy_directory(&source_path, &destination_path, display_path)?;
        } else {
            fs::copy(&source_path, &destination_path)
                .map_err(|error| FsError::from_io(display_path, error))?;
        }
    }
    Ok(())
}

/// A `std::fs`-backed [`Storage`] rooted at a fixed directory.
pub struct DirStorage {
    base_dir: PathBuf,
    cache_dir: PathBuf,
}

impl DirStorage {
    /// Creates storage rooted at `base_dir`, with the cache sharing that root.
    pub fn new(base_dir: PathBuf) -> Self {
        Self::with_cache_dir(base_dir.clone(), base_dir)
    }

    /// Creates storage rooted at `base_dir`, with cached files rooted at
    /// `cache_dir`.
    pub fn with_cache_dir(base_dir: PathBuf, cache_dir: PathBuf) -> Self {
        Self {
            base_dir,
            cache_dir,
        }
    }

    /// Resolves a relative storage or cache path against this backend's base
    /// directory.
    pub fn resolve(&self, path: &str) -> PathBuf {
        self.base_dir.join(path)
    }

    fn resolve_cache(&self, path: &str) -> PathBuf {
        self.cache_dir.join(path)
    }
}

impl Storage for DirStorage {
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        fs::read(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn read_to_string(&self, path: &str) -> Result<String, FsError> {
        fs::read_to_string(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn write_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let full = self.resolve(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|e| FsError::from_io(path, e))?;
        }
        fs::write(&full, data).map_err(|e| FsError::from_io(path, e))
    }

    fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, FsError> {
        let file = fs::File::open(self.resolve(path)).map_err(|e| FsError::from_io(path, e))?;
        Ok(Box::new(file))
    }

    fn open_write(&self, path: &str) -> Result<Box<dyn Write + Send>, FsError> {
        let full = self.resolve(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|e| FsError::from_io(path, e))?;
        }
        let file = fs::File::create(&full).map_err(|e| FsError::from_io(path, e))?;
        Ok(Box::new(file))
    }

    fn create_dir_all(&self, path: &str) -> Result<(), FsError> {
        fs::create_dir_all(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn path_exists(&self, path: &str) -> bool {
        self.resolve(path).exists()
    }

    fn remove_file(&self, path: &str) -> Result<(), FsError> {
        fs::remove_file(self.resolve(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn read_cache_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        fs::read(self.resolve_cache(path)).map_err(|e| FsError::from_io(path, e))
    }

    fn write_cache_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let full = self.resolve_cache(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|e| FsError::from_io(path, e))?;
        }
        fs::write(&full, data).map_err(|e| FsError::from_io(path, e))
    }

    fn cache_path_exists(&self, path: &str) -> bool {
        self.resolve_cache(path).exists()
    }
}

/// Desktop storage: rooted at the process working directory.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub struct DesktopStorage {
    inner: DirStorage,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl DesktopStorage {
    /// Creates desktop storage rooted at the current working directory, with
    /// cached files in the user cache directory when available.
    pub fn new() -> Self {
        let cwd = std::env::current_dir().unwrap_or_default();
        let cache_dir = dirs::cache_dir().unwrap_or_else(|| cwd.clone());
        Self {
            inner: DirStorage::with_cache_dir(cwd, cache_dir),
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Default for DesktopStorage {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Storage for DesktopStorage {
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        self.inner.read_bytes(path)
    }

    fn read_to_string(&self, path: &str) -> Result<String, FsError> {
        self.inner.read_to_string(path)
    }

    fn write_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        self.inner.write_bytes(path, data)
    }

    fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, FsError> {
        self.inner.open_read(path)
    }

    fn open_write(&self, path: &str) -> Result<Box<dyn Write + Send>, FsError> {
        self.inner.open_write(path)
    }

    fn create_dir_all(&self, path: &str) -> Result<(), FsError> {
        self.inner.create_dir_all(path)
    }

    fn path_exists(&self, path: &str) -> bool {
        self.inner.path_exists(path)
    }

    fn remove_file(&self, path: &str) -> Result<(), FsError> {
        self.inner.remove_file(path)
    }

    fn read_cache_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        self.inner.read_cache_bytes(path)
    }

    fn write_cache_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        self.inner.write_cache_bytes(path, data)
    }

    fn cache_path_exists(&self, path: &str) -> bool {
        self.inner.cache_path_exists(path)
    }
}

/// Recursively collects file paths under `dir`, relative to `root`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if let Ok(relative) = path.strip_prefix(root) {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn collect_dirs(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
            collect_dirs(root, &path, out);
        }
    }
}
