//! Cross-platform file access abstraction for Ignit.
//!
//! Splits I/O into two namespaces:
//! - **Assets**: bundled resources (e.g. `"Models/foo.glb"`,
//!   `"Shaders/pbr.wgsl"`). Paths are relative to the asset root and carry no
//!   `Assets/` prefix. Packaged mobile assets are read-only; desktop builds can
//!   opt into capability-gated editor mutations (create folders, copy, rename,
//!   move, remove) through the `*_asset*` mutation methods.
//! - **Storage**: read-write application data (IBL cache, saved scenes, logs).
//!
//! Platform behavior:
//! - **Desktop**: assets resolve against `<cwd>/Assets`, storage against `<cwd>`.
//! - **Android**: assets are read through `AAssetManager` from the APK; storage
//!   lands in the app's internal data directory.
//! - **iOS**: assets are read from the app bundle's resource directory; storage
//!   uses the app's Documents directory.
//!
//! The process-wide instance is accessed via [`FileManager::global`]. On Android
//! and iOS it must be initialized first from the platform entry point through
//! the platform-specific `init_android_global` / `init_ios_global` helpers
//! (wired up by the `#[ignit::main]` attribute).
//!
//! [`FileManager::asset_catalog`] builds the platform-agnostic runtime
//! [`AssetCatalog`]: logical forward-slash paths relative to the asset root,
//! optional URLs/sizes/hashes/metadata, and optional modification times.
//! Backends without directory listing can return a prebuilt catalog from
//! [`AssetSource::catalog`] or load a deterministic JSON
//! [`AssetCatalogManifest`] for static/web targets. Logical paths stay
//! separate from physical URLs and exclude the authoring-only `Sources/`
//! tree.
//!
//! ```
//! use std::path::PathBuf;
//! use ignit_file_manager::{DirStorage, Storage};
//!
//! let storage = DirStorage::new(PathBuf::from("saved"));
//! assert_eq!(storage.resolve("scene.ron"), PathBuf::from("saved/scene.ron"));
//! # let _: &dyn Storage = &storage;
//! ```

#[cfg(target_os = "android")]
mod android;
mod catalog;
mod dir;
mod error;
#[cfg(target_os = "ios")]
mod ios;

pub use catalog::{
    ASSET_CATALOG_FORMAT_VERSION, AssetCatalog, AssetCatalogCapabilities, AssetCatalogEntry,
    AssetCatalogError, AssetCatalogManifest,
};

#[cfg(target_os = "android")]
pub use android::{AndroidAssetSource, AndroidStorage};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use dir::{DesktopAssetSource, DesktopStorage};
#[cfg(target_os = "ios")]
pub use ios::{IosAssetSource, IosStorage};

pub use dir::DirStorage;

pub use error::FsError;

use std::{
    io::{Read, Write},
    sync::OnceLock,
};

/// Bundled asset access, with optional capability-gated runtime mutations.
pub trait AssetSource: Send + Sync {
    /// Reads the full contents of an asset as bytes.
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError>;
    /// Reads the full contents of an asset as UTF-8 text.
    fn read_to_string(&self, path: &str) -> Result<String, FsError>;
    /// Lists the files under `dir`, recursively, as forward-slash paths
    /// relative to `dir` itself (e.g. `"sub/foo.wgsl"`).
    fn list_dir(&self, dir: &str) -> Result<Vec<String>, FsError>;
    /// Lists the subdirectories under `dir`, recursively, as forward-slash
    /// paths relative to `dir` itself. Backends without directory entries
    /// return an empty list.
    fn list_dirs(&self, dir: &str) -> Result<Vec<String>, FsError> {
        let _ = dir;
        Ok(Vec::new())
    }
    /// Whether the given asset path exists.
    fn path_exists(&self, path: &str) -> bool;
    /// Last modification time of the asset, when the backend can report one.
    ///
    /// Mobile backends return `None`; hot reload is desktop-only in v1.7.
    fn modified(&self, _path: &str) -> Option<std::time::SystemTime> {
        None
    }
    /// Optional prebuilt catalog for backends without runtime directory
    /// listing, such as a static web build using a generated manifest.
    ///
    /// Backends that return `None` are scanned through [`Self::list_dir`].
    fn catalog(&self) -> Option<AssetCatalog> {
        None
    }
    /// Whether this backend supports runtime asset mutation such as creating
    /// folders, renaming, cutting/moving, and deleting assets.
    ///
    /// Packaged mobile and static web assets are read-only; desktop editing
    /// returns `true`.
    fn can_mutate(&self) -> bool {
        false
    }
    /// Creates a directory under the asset root.
    fn create_dir(&self, path: &str) -> Result<(), FsError> {
        let _ = path;
        Err(FsError::Unsupported("create directory".to_string()))
    }
    /// Removes a file or directory under the asset root.
    fn remove(&self, path: &str) -> Result<(), FsError> {
        let _ = path;
        Err(FsError::Unsupported("remove asset".to_string()))
    }
    /// Renames or moves a file or directory under the asset root.
    fn rename(&self, from: &str, to: &str) -> Result<(), FsError> {
        let _ = (from, to);
        Err(FsError::Unsupported("rename asset".to_string()))
    }
    /// Copies a file or directory under the asset root.
    fn copy(&self, from: &str, to: &str) -> Result<(), FsError> {
        let _ = (from, to);
        Err(FsError::Unsupported("copy asset".to_string()))
    }
    /// Writes a new file under the asset root.
    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let _ = (path, data);
        Err(FsError::Unsupported("write asset".to_string()))
    }
}

/// Read-write application storage.
pub trait Storage: Send + Sync {
    /// Reads the full contents of a stored file as bytes.
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError>;
    /// Reads the full contents of a stored file as UTF-8 text.
    fn read_to_string(&self, path: &str) -> Result<String, FsError>;
    /// Writes bytes to a stored file, creating parent directories as needed.
    fn write_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError>;
    /// Opens a stored file for reading.
    fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, FsError>;
    /// Opens a stored file for writing (truncating), creating parent
    /// directories as needed.
    fn open_write(&self, path: &str) -> Result<Box<dyn Write + Send>, FsError>;
    /// Recursively creates a directory.
    fn create_dir_all(&self, path: &str) -> Result<(), FsError>;
    /// Whether the given stored path exists.
    fn path_exists(&self, path: &str) -> bool;

    /// Deletes a stored file, if it exists.
    fn remove_file(&self, path: &str) -> Result<(), FsError>;

    /// Reads the full contents of a cached file as bytes.
    fn read_cache_bytes(&self, path: &str) -> Result<Vec<u8>, FsError>;
    /// Writes bytes to a cached file, creating parent directories as needed.
    fn write_cache_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError>;
    /// Whether the given cached path exists.
    fn cache_path_exists(&self, path: &str) -> bool;
}

fn validate_mutation_path(path: &str) -> Result<String, FsError> {
    if path.is_empty()
        || path != path.trim()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
    {
        return Err(FsError::InvalidPath(path.to_string()));
    }
    let mut segments = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains(':')
            || segment.contains('\0')
        {
            return Err(FsError::InvalidPath(path.to_string()));
        }
        segments.push(segment);
    }
    if segments
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case("Sources"))
    {
        return Err(FsError::InvalidPath(path.to_string()));
    }
    Ok(segments.join("/"))
}

/// The process-wide file manager.
pub struct FileManager {
    assets: Box<dyn AssetSource>,
    storage: Box<dyn Storage>,
}

static GLOBAL: OnceLock<FileManager> = OnceLock::new();

impl FileManager {
    /// Builds a [`FileManager`] from custom asset and storage backends.
    ///
    /// Useful for embedding with a custom asset root or for tests. The
    /// process-wide instance used by [`FileManager::global`] is unaffected.
    pub fn new(assets: Box<dyn AssetSource>, storage: Box<dyn Storage>) -> Self {
        Self { assets, storage }
    }

    /// Returns the process-wide [`FileManager`].
    ///
    /// On desktop this lazily initializes a working-directory-backed backend.
    /// On Android and iOS the backend must have been set up first via the
    /// platform-specific `init_android_global` / `init_ios_global` helpers,
    /// otherwise [`FsError::NotInitialized`] is returned.
    pub fn global() -> Result<&'static FileManager, FsError> {
        #[cfg(target_os = "android")]
        {
            GLOBAL.get().ok_or(FsError::NotInitialized)
        }

        #[cfg(target_os = "ios")]
        {
            GLOBAL.get().ok_or(FsError::NotInitialized)
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            Ok(GLOBAL.get_or_init(|| FileManager {
                assets: Box::new(DesktopAssetSource::new()),
                storage: Box::new(DesktopStorage::new()),
            }))
        }
    }

    /// Initializes the Android backend from the native activity handed to
    /// `android_main`. Generated by the `#[ignit::main]` attribute before
    /// the event loop is created.
    #[cfg(target_os = "android")]
    pub fn init_android_global(
        asset_manager: ndk::asset::AssetManager,
        data_dir: Option<std::path::PathBuf>,
    ) -> Result<(), FsError> {
        let data_dir = data_dir.unwrap_or_default();
        let _ = GLOBAL.set(FileManager {
            assets: Box::new(AndroidAssetSource::new(asset_manager)),
            storage: Box::new(AndroidStorage::new(data_dir)),
        });
        Ok(())
    }

    /// Initializes the iOS backend. Generated by the `#[ignit::main]`
    /// attribute before the event loop is created. Assets are read from the app bundle's
    /// resource directory; storage uses the app's Documents directory.
    #[cfg(target_os = "ios")]
    pub fn init_ios_global() -> Result<(), FsError> {
        let storage = IosStorage::new();
        let _ = GLOBAL.set(FileManager {
            assets: Box::new(IosAssetSource::new()),
            storage: Box::new(storage),
        });
        Ok(())
    }

    /// Reads an asset as bytes.
    pub fn read_asset_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        self.assets.read_bytes(path)
    }

    /// Reads an asset as UTF-8 text.
    pub fn read_asset_to_string(&self, path: &str) -> Result<String, FsError> {
        self.assets.read_to_string(path)
    }

    /// Lists files under an asset directory (recursively, relative paths).
    pub fn list_asset_dir(&self, dir: &str) -> Result<Vec<String>, FsError> {
        self.assets.list_dir(dir)
    }

    /// Lists subdirectories under an asset directory (recursively, relative
    /// paths). Backends without directory entries return an empty list.
    pub fn list_asset_directories(&self, dir: &str) -> Result<Vec<String>, FsError> {
        self.assets.list_dirs(dir)
    }

    /// Builds the platform-agnostic runtime asset catalog.
    ///
    /// Uses the backend's prebuilt catalog when it provides one (for example
    /// a manifest-backed web source) and otherwise scans the asset source.
    /// Logical paths are relative to the runtime asset root and exclude the
    /// authoring-only `Sources/` tree.
    pub fn asset_catalog(&self) -> Result<AssetCatalog, AssetCatalogError> {
        if let Some(catalog) = self.assets.catalog() {
            return Ok(catalog);
        }
        AssetCatalog::from_source(&*self.assets)
    }

    /// Whether runtime asset mutations are available on this backend.
    pub fn asset_mutations_supported(&self) -> bool {
        self.assets.can_mutate()
    }

    /// Creates a directory under the runtime asset root.
    pub fn create_asset_dir(&self, path: &str) -> Result<(), FsError> {
        let path = validate_mutation_path(path)?;
        if !self.assets.can_mutate() {
            return Err(FsError::Unsupported("create directory".to_string()));
        }
        if self.assets.path_exists(&path) {
            return Err(FsError::Io(
                path,
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
            ));
        }
        self.assets.create_dir(&path)
    }

    /// Removes a file or directory under the runtime asset root.
    pub fn remove_asset(&self, path: &str) -> Result<(), FsError> {
        let path = validate_mutation_path(path)?;
        if !self.assets.can_mutate() {
            return Err(FsError::Unsupported("remove asset".to_string()));
        }
        self.assets.remove(&path)
    }

    /// Copies a file or directory under the runtime asset root.
    pub fn copy_asset(&self, from: &str, to: &str) -> Result<(), FsError> {
        let from = validate_mutation_path(from)?;
        let to = validate_mutation_path(to)?;
        if !self.assets.can_mutate() {
            return Err(FsError::Unsupported("copy asset".to_string()));
        }
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(FsError::InvalidPath(to));
        }
        if !self.assets.path_exists(&from) {
            return Err(FsError::NotFound(from));
        }
        if self.assets.path_exists(&to) {
            return Err(FsError::Io(
                to.clone(),
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
            ));
        }
        self.assets.copy(&from, &to)
    }

    /// Writes a new file under the runtime asset root.
    pub fn create_asset_file(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        let path = validate_mutation_path(path)?;
        if !self.assets.can_mutate() {
            return Err(FsError::Unsupported("write asset".to_string()));
        }
        if self.assets.path_exists(&path) {
            return Err(FsError::Io(
                path.clone(),
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
            ));
        }
        self.assets.write_file(&path, data)
    }

    /// Renames or moves a file or directory under the runtime asset root.
    pub fn rename_asset(&self, from: &str, to: &str) -> Result<(), FsError> {
        let from = validate_mutation_path(from)?;
        let to = validate_mutation_path(to)?;
        if !self.assets.can_mutate() {
            return Err(FsError::Unsupported("rename asset".to_string()));
        }
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(FsError::InvalidPath(to));
        }
        if !self.assets.path_exists(&from) {
            return Err(FsError::NotFound(from));
        }
        if self.assets.path_exists(&to) {
            return Err(FsError::Io(
                to.clone(),
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
            ));
        }
        self.assets.rename(&from, &to)
    }

    /// Whether an asset exists.
    pub fn asset_exists(&self, path: &str) -> bool {
        self.assets.path_exists(path)
    }

    /// Last modification time of an asset, when the backend supports it.
    pub fn asset_modified(&self, path: &str) -> Option<std::time::SystemTime> {
        self.assets.modified(path)
    }

    /// Reads a stored file as bytes.
    pub fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        self.storage.read_bytes(path)
    }

    /// Reads a stored file as UTF-8 text.
    pub fn read_to_string(&self, path: &str) -> Result<String, FsError> {
        self.storage.read_to_string(path)
    }

    /// Writes bytes to a stored file.
    pub fn write_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        self.storage.write_bytes(path, data)
    }

    /// Opens a stored file for reading.
    pub fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, FsError> {
        self.storage.open_read(path)
    }

    /// Opens a stored file for writing.
    pub fn open_write(&self, path: &str) -> Result<Box<dyn Write + Send>, FsError> {
        self.storage.open_write(path)
    }

    /// Recursively creates a directory in storage.
    pub fn create_dir_all(&self, path: &str) -> Result<(), FsError> {
        self.storage.create_dir_all(path)
    }

    /// Whether a stored path exists.
    pub fn storage_path_exists(&self, path: &str) -> bool {
        self.storage.path_exists(path)
    }

    /// Deletes a stored file, if it exists.
    pub fn remove_file(&self, path: &str) -> Result<(), FsError> {
        self.storage.remove_file(path)
    }

    /// Reads a cached file as bytes.
    pub fn read_cache_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        self.storage.read_cache_bytes(path)
    }

    /// Writes bytes to a cached file.
    pub fn write_cache_bytes(&self, path: &str, data: &[u8]) -> Result<(), FsError> {
        self.storage.write_cache_bytes(path, data)
    }

    /// Whether a cached path exists.
    pub fn cache_path_exists(&self, path: &str) -> bool {
        self.storage.cache_path_exists(path)
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::*;

    #[test]
    fn create_asset_file_writes_new_files_and_rejects_existing_paths() {
        let root = std::env::temp_dir().join(format!(
            "ignit_file_manager_create_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let assets = root.join("Assets");
        let manager = FileManager::new(
            Box::new(DesktopAssetSource::with_base_dir(assets.clone())),
            Box::new(DirStorage::new(root.clone())),
        );
        manager
            .create_asset_file("Scenes/New Level.ron", b"scene")
            .unwrap();
        assert!(manager.asset_exists("Scenes/New Level.ron"));
        assert_eq!(
            std::fs::read_to_string(assets.join("Scenes/New Level.ron")).unwrap(),
            "scene"
        );
        assert!(matches!(
            manager.create_asset_file("Scenes/New Level.ron", b"again"),
            Err(FsError::Io(_, error)) if error.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert!(manager.create_asset_file("../escape.ron", b"bad").is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
