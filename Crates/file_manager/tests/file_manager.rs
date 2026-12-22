//! Desktop-focused tests for the [`FileManager`](crate::FileManager) backends.
//!
//! The Android backends cannot be exercised on the host, so these only cover the
//! `std::fs`-backed storage and asset behavior.

use ignit_file_manager::{AssetSource, DesktopAssetSource, FileManager, FsError, Storage};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ignit_fm_test_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn storage_write_read_round_trip() {
    let base = temp_dir("round_trip");
    let storage = ignit_file_manager::DirStorage::new(base.clone());

    storage
        .write_bytes("nested/dir/file.bin", &[1, 2, 3, 4])
        .expect("write creates parent dirs");
    assert!(storage.path_exists("nested/dir/file.bin"));

    let bytes = storage
        .read_bytes("nested/dir/file.bin")
        .expect("read back");
    assert_eq!(bytes, vec![1, 2, 3, 4]);

    let text = "hello storage";
    storage
        .write_bytes("nested/note.txt", text.as_bytes())
        .expect("write text");
    assert_eq!(
        storage
            .read_to_string("nested/note.txt")
            .expect("read text"),
        text
    );

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn desktop_asset_source_lists_nested_folders_recursively() {
    let root = temp_dir("nested_assets");
    let assets = root.join("Assets");
    let storage = ignit_file_manager::DirStorage::new(assets.clone());
    storage
        .write_bytes("Props/Nested/Crate.glb", b"model")
        .expect("write nested model");
    storage
        .write_bytes("Art/Env/Sky/cliff.dds", b"texture")
        .expect("write nested texture");
    let source = DesktopAssetSource::with_base_dir(assets);

    let mut listed = source.list_dir("").expect("list asset root");
    listed.sort();
    assert_eq!(
        listed,
        vec!["Art/Env/Sky/cliff.dds", "Props/Nested/Crate.glb"]
    );
    assert_eq!(
        source.list_dir("Art/Env").expect("list nested folder"),
        vec!["Sky/cliff.dds"]
    );
    storage
        .create_dir_all("Empty/Nested")
        .expect("create empty folder");
    let mut dirs = source.list_dirs("").expect("list directories");
    dirs.sort();
    assert_eq!(
        dirs,
        vec![
            "Art",
            "Art/Env",
            "Art/Env/Sky",
            "Empty",
            "Empty/Nested",
            "Props",
            "Props/Nested"
        ]
    );
    assert!(source.path_exists("Props/Nested/Crate.glb"));
    assert!(source.modified("Props/Nested/Crate.glb").is_some());

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn asset_catalog_matches_recursive_listing_and_excludes_sources() {
    let root = temp_dir("catalog_parity");
    let assets = root.join("Assets");
    let storage = ignit_file_manager::DirStorage::new(assets.clone());
    storage
        .write_bytes("Props/Nested/Crate.glb", b"model")
        .expect("write nested model");
    storage
        .write_bytes("Art/Env/Sky/cliff.dds", b"texture")
        .expect("write nested texture");
    storage
        .write_bytes("Sources/Raw/Crate.blend", b"source")
        .expect("write source");
    storage
        .create_dir_all("Empty/Nested")
        .expect("create empty folder");
    let manager = FileManager::new(
        Box::new(DesktopAssetSource::with_base_dir(assets.clone())),
        Box::new(ignit_file_manager::DirStorage::new(root.clone())),
    );

    let catalog = manager.asset_catalog().expect("catalog");
    let mut expected = manager
        .list_asset_dir("")
        .expect("list root")
        .into_iter()
        .filter(|path| !path.starts_with("Sources/"))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(
        catalog
            .entries()
            .iter()
            .map(|entry| entry.logical_path.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(catalog.capabilities().can_mutate);
    assert!(catalog.capabilities().has_directory_listing);
    assert!(manager.asset_mutations_supported());
    assert!(
        catalog
            .folders()
            .iter()
            .any(|folder| folder == "Empty/Nested")
    );
    assert!(
        catalog
            .entries()
            .iter()
            .all(|entry| entry.modified.is_some())
    );
    assert!(catalog.exists("Props/Nested/Crate.glb"));
    assert!(!catalog.exists("Sources/Raw/Crate.blend"));
    assert!(!catalog.exists("https://example.invalid/Props/Nested/Crate.glb"));
    assert_eq!(
        catalog
            .list_dir("Art/Env")
            .iter()
            .map(|entry| entry.logical_path.as_str())
            .collect::<Vec<_>>(),
        vec!["Art/Env/Sky/cliff.dds"]
    );
    assert_eq!(
        catalog.signature(),
        manager.asset_catalog().unwrap().signature()
    );

    let _ = std::fs::remove_dir_all(root);
}

struct NoMtimeAssetSource {
    files: Vec<&'static str>,
}

impl AssetSource for NoMtimeAssetSource {
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, FsError> {
        if self.files.contains(&path) {
            Ok(Vec::new())
        } else {
            Err(FsError::NotFound(path.to_string()))
        }
    }

    fn read_to_string(&self, path: &str) -> Result<String, FsError> {
        self.read_bytes(path).map(|_| String::new())
    }

    fn list_dir(&self, _dir: &str) -> Result<Vec<String>, FsError> {
        Ok(self.files.iter().map(|path| (*path).to_string()).collect())
    }

    fn path_exists(&self, path: &str) -> bool {
        self.files.contains(&path)
    }

    fn modified(&self, _path: &str) -> Option<std::time::SystemTime> {
        None
    }
}

#[test]
fn catalog_and_refresh_do_not_require_mtimes() {
    let source = NoMtimeAssetSource {
        files: vec!["Props/Robot.glb", "Art/plate.png", "Sources/raw.fbx"],
    };
    let manager = FileManager::new(
        Box::new(source),
        Box::new(ignit_file_manager::DirStorage::new(temp_dir(
            "catalog_nomtime",
        ))),
    );
    let catalog = manager.asset_catalog().expect("catalog without mtime");
    assert_eq!(
        catalog
            .entries()
            .iter()
            .map(|entry| entry.logical_path.as_str())
            .collect::<Vec<_>>(),
        vec!["Art/plate.png", "Props/Robot.glb"]
    );
    assert!(
        catalog
            .entries()
            .iter()
            .all(|entry| entry.modified.is_none())
    );
    let signature = catalog.signature();
    assert_eq!(manager.asset_catalog().unwrap().signature(), signature);

    let manifest = catalog.to_manifest_json().expect("manifest");
    let restored = ignit_file_manager::AssetCatalog::from_manifest_json(&manifest).expect("parse");
    assert_eq!(restored.entries(), catalog.entries());
    assert_eq!(restored.folders(), catalog.folders());
    assert!(restored.exists("Props/Robot.glb"));
    assert!(!restored.exists("https://cdn.example/Props/Robot.glb"));
}

#[test]
fn desktop_asset_mutations_create_rename_move_and_remove_nested_paths() {
    let root = temp_dir("asset_mutations");
    let assets = root.join("Assets");
    let manager = FileManager::new(
        Box::new(DesktopAssetSource::with_base_dir(assets.clone())),
        Box::new(ignit_file_manager::DirStorage::new(root.clone())),
    );
    manager.create_asset_dir("Props").expect("create folder");
    assert!(manager.asset_exists("Props"));
    std::fs::write(assets.join("Props/old.txt"), b"data").expect("write asset");
    manager
        .rename_asset("Props/old.txt", "Art/Textures/new.txt")
        .expect("move asset creates parent");
    assert!(!manager.asset_exists("Props/old.txt"));
    assert!(manager.asset_exists("Art/Textures/new.txt"));
    assert!(
        manager
            .rename_asset("Art/Textures/new.txt", "Art/Textures/new.txt")
            .is_err()
    );
    std::fs::write(assets.join("Art/Textures/other.txt"), b"other").expect("write destination");
    assert!(
        manager
            .rename_asset("Art/Textures/new.txt", "Art/Textures/other.txt")
            .is_err()
    );
    manager
        .copy_asset("Art/Textures/new.txt", "Art/Textures/copied.txt")
        .expect("copy asset");
    assert!(manager.asset_exists("Art/Textures/new.txt"));
    assert!(manager.asset_exists("Art/Textures/copied.txt"));
    manager.copy_asset("Art", "ArtCopy").expect("copy folder");
    assert!(manager.asset_exists("ArtCopy/Textures/new.txt"));
    assert!(manager.asset_exists("ArtCopy/Textures/copied.txt"));
    assert!(manager.copy_asset("Art", "ArtCopy").is_err());
    assert!(manager.copy_asset("Art", "Art/Inside").is_err());
    assert!(manager.remove_asset("Art").is_ok());
    assert!(!manager.asset_exists("Art"));
    assert!(manager.remove_asset("ArtCopy").is_ok());
    assert!(manager.remove_asset("../escape").is_err());
    assert!(manager.create_asset_dir("Sources").is_err());

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn storage_missing_file_is_not_found() {
    let base = temp_dir("missing");
    let storage = ignit_file_manager::DirStorage::new(base.clone());

    assert!(matches!(
        storage.read_bytes("does/not/exist.bin"),
        Err(ignit_file_manager::FsError::NotFound(_))
    ));
    assert!(!storage.path_exists("does/not/exist.bin"));

    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn cache_namespace_is_separate_from_storage() {
    let base = temp_dir("cache");
    let cache = temp_dir("cache_dir");
    let storage = ignit_file_manager::DirStorage::with_cache_dir(base.clone(), cache.clone());

    storage
        .write_cache_bytes("Ignit/IBLs/abc.bin", &[9, 8, 7])
        .expect("write cache creates parent dirs");
    assert!(storage.cache_path_exists("Ignit/IBLs/abc.bin"));
    assert_eq!(
        storage
            .read_cache_bytes("Ignit/IBLs/abc.bin")
            .expect("read cache"),
        vec![9, 8, 7]
    );

    // The cache write must not appear in the storage namespace.
    assert!(!storage.path_exists("Ignit/IBLs/abc.bin"));

    let _ = std::fs::remove_dir_all(base);
    let _ = std::fs::remove_dir_all(cache);
}

#[test]
fn desktop_cache_uses_platform_cache_dir() {
    let fm = FileManager::global().expect("global file manager");

    // Writing through the cache namespace must end up under the platform cache
    // dir, not the working directory.
    let probe = "ignit_fm_cache_probe.bin";
    fm.write_cache_bytes(probe, &[1, 2, 3])
        .expect("write cache");
    assert!(fm.cache_path_exists(probe));

    let cache_dir = dirs::cache_dir().expect("desktop cache dir exists");
    assert!(cache_dir.join(probe).exists());
    assert!(!std::env::current_dir().unwrap().join(probe).exists());

    let _ = std::fs::remove_file(cache_dir.join(probe));
}

#[test]
fn global_file_manager_resolves_from_working_directory() {
    // Runs from the package root; write a probe into the current working dir's
    // `Assets/` and confirm the global (desktop) backend reads it back.
    let fm = FileManager::global().expect("global file manager");
    let probe = "file_manager_global_probe.txt";
    let base = std::env::current_dir().expect("cwd");
    let assets = base.join("Assets");
    let _ = std::fs::create_dir_all(&assets);
    std::fs::write(assets.join(probe), "probe").expect("write probe");

    assert!(fm.asset_exists(probe));
    assert_eq!(fm.read_asset_to_string(probe).expect("read probe"), "probe");

    let _ = std::fs::remove_file(assets.join(probe));
}
