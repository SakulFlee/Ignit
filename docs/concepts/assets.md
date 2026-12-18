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
- Use its storage and cache methods for writable data.
- Never write into the asset directory; runtime writes belong in storage or
  cache locations.

## Importing glTF at runtime

Runtime imports go through `ImportQueueResource`. The importer owns a rayon
pool and reports results through the ECS; models, cameras, lights, and
animation clips arrive as entities when the import completes.

```rust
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

Meshes and materials can be built at runtime with `ignit_procgeo` instead of
loaded from files. The `SceneBuilder` API creates meshes, materials, lights,
cameras, environments, and optional physics declarations, and produces
`ModelDescriptor` data that goes through the same realization path as imported
models. The all-in-one scene and several examples are authored this way.

## Audio and textures

- Audio clips are addressed by paths under `Assets/`, such as
  `Audio/room_enter.wav`, and decoded on a worker thread. See
  [Audio overview](../audio/README.md).
- Textures, including block-compressed DDS files, load through
  `TextureDescriptor`. See
  [Compressed textures](../rendering/compressed-textures.md).

## Related reference

- [Asset conversion](../reference/assets.md)
- [Projects and the CLI](../getting-started/projects.md)
