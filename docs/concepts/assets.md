# Assets and the content pipeline

Every Ignit project owns its assets. There is no repository-wide asset tree and
no global asset server: a project keeps its files under `Assets/`, and the
engine reads them through a small cross-platform I/O layer.

## Two asset directories

| Directory | Holds | Notes |
|-----------|-------|-------|
| `Assets/Sources/` | Authoring inputs: `.blend`, FBX, OBJ, glTF/GLB, DAE, STL, PLY, USD, ABC, X3D | Excluded from Android APKs and iOS bundles |
| `Assets/Models/` | Finished runtime glTF | Files that need no conversion go here directly |

`ignit convert` exports `Assets/Sources/` to `Assets/Models/`, choosing GLB by
default. `ignit build` and `ignit run` convert stale inputs before invoking
Cargo, so normal builds stay in sync. See
[Asset conversion](../reference/assets.md) for per-file overrides and Blender
configuration.

```shell
ignit convert                              # convert stale inputs
ignit convert Assets/Sources/Crate.fbx     # convert one file
ignit convert --check                      # report stale outputs only
```

## Reading assets at runtime

`FileManager` is the cross-platform I/O facade. `FileManager::global()` reads
from `Assets/` on desktop, the APK on Android, and the bundle on iOS.

- Use its `*_asset_*` methods for read-only game data.
- Use its storage and cache methods for writable runtime data such as saves,
  logs, and caches.
- Editor asset operations use the capability-gated mutation APIs
  (`asset_mutations_supported`, `create_asset_dir`, `create_asset_file`,
  `rename_asset`, and `remove_asset`). Desktop backends support mutation;
  packaged mobile and static web backends stay read-only. Gameplay code should
  not write into the asset directory directly.

## Runtime asset catalog

`FileManager` also exposes a platform-agnostic `AssetCatalog`
(`FileManager::asset_catalog()`). The catalog describes the runtime asset set
using **logical paths**: forward-slash paths relative to `Assets/` without an
`Assets/` prefix. Logical paths are the stable identifiers used by scene
documents, saves, previews, drag-and-drop payloads, and importers; they never
contain absolute filesystem paths or storage URLs.

- Desktop, Android, and iOS backends can be scanned into a catalog; the
  cached entry metadata includes an optional modification time (mobile
  backends report `None`).
- Manifests list files and may also list explicit empty `folders`; desktop
  scans report subdirectories directly, so a folder created in the Project
  Explorer appears before it contains files.
- Manifest-backed targets such as static web builds can provide a prebuilt
  JSON catalog with `format_version`, optional `build_id`, and entries carrying
  logical path, optional URL, size, content hash, and type metadata. URLs stay
  separate from logical paths and are used only by fetch/preload layers.
- Catalog validation rejects unsafe paths, duplicates, and case-only path
  collisions so web URLs, Windows, and case-sensitive hosts agree. Authoring
  inputs under `Assets/Sources/` are always excluded from the runtime catalog.
- `AssetCatalogCapabilities` records whether a backend can mutate assets and
  whether it was built from live directory listing; the Project Explorer
  right-click file menu is gated on this, and static web targets remain
  read-only. Desktop mutations create, copy, delete, rename, and cut/paste/move
  files and folders under the runtime `Assets/` root while rejecting unsafe
  paths and `Sources/`.

```rust
# extern crate ignit;
use ignit::file_manager::FileManager;

let catalog = FileManager::global()
    .expect("FileManager is initialized")
    .asset_catalog()
    .expect("asset catalog");
if catalog.exists("Props/Robots/Drone.glb") {
    println!("found runtime asset");
}
```

Previews and glTF imports resolve logical paths through the same asset APIs
(`asset_exists` / `read_asset_bytes`), so a web backend can preload its
manifest-selected assets asynchronously and then answer the synchronous engine
reads from memory without touching the filesystem.

## Importing glTF at runtime

Runtime imports go through `ImportQueueResource`. The importer owns a rayon
pool and reports results through the ECS; models, cameras, lights, and
animation clips arrive as entities when the import completes.

```rust
# extern crate ignit;
use ignit::importer::{GltfImport, ImportTask};

let task = ImportTask::Gltf {
    file_path: "Models/Helmet.glb".into(),
    task: GltfImport::WholeFile,
};
```

`GltfPlaced` composes scene-space placements under each imported model
instance, which is how the all-in-one example places multiple helmet instances
and Fox variants from one file. Imported skins and clips become
`AnimationClips`; `AnimationPlayer::crossfade` blends between them. glTF lights
are imported through `KHR_lights_punctual`.

The importer can also generate collision descriptions when asked with
`GltfImporter::import_with_physics`; see
[3D physics](../physics/3d.md).

## Procedural content

Meshes, materials, audio sources/zones, and other scene content can be built at
runtime with `ignit_procgeo` instead of loaded from files. The `SceneBuilder`
API creates meshes, materials, lights, audio sources and zones (including
triggers), cameras, environments, and optional physics declarations, and
produces `ModelDescriptor` data that goes through the same realization path as
imported models. The all-in-one scene and several examples are authored this
way.

## Audio and textures

- Audio clips are addressed by paths under `Assets/`, such as
  `Audio/room_enter.wav`, and decoded on a worker thread. See
  [Audio overview](../audio/index.html).
- Textures, including block-compressed DDS files, load through
  `TextureDescriptor`. See
  [Compressed textures](../rendering/compressed-textures.md).

## Related reference

- [Asset conversion](../reference/assets.md)
- [Projects and the CLI](../getting-started/projects.md)
