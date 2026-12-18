# Asset conversion

Authoring assets live in `Assets/Sources/`; `ignit convert` exports them to
glTF under `Assets/Models/`. It accepts Blender projects and common interchange
formats (FBX, OBJ, glTF/GLB, DAE, STL, PLY, USD, ABC, and X3D) and writes GLB by
default.

```shell
ignit convert                              # convert stale inputs
ignit convert Assets/Sources/Crate.fbx     # convert one file
ignit convert --check                      # report stale outputs
```

`ignit build` and `ignit run` convert stale assets before building; pass
`--skip-assets` or set `IGNIT_SKIP_ASSET_CONVERSION=1` to bypass the check.
Files already in `Assets/Models/` that need no conversion are shipped directly
and never converted. `Assets/Sources/` is excluded from Android APKs and iOS app
bundles.

## Per-file overrides

Each input can have a sibling `<name>.<ext>.toml` for overrides:

```toml
format = "glb"                 # glb | gltf | gltf+bin
# output = "Models/Crate.glb"  # relative to Assets/

[blender.export]
cameras = true
lights = true
animations = true
apply_modifiers = true
```

## Blender

Conversion runs Blender headlessly. Blender is resolved in this order:

1. `--blender` on the command line,
2. the `BLENDER` environment variable,
3. `[assets] blender_path` in `Ignit.toml`,
4. a managed pinned LTS build in the Ignit cache,
5. `blender` on `PATH`.

The CLI can download a pinned LTS build into `<cache>/Ignit/blender`.
Non-interactive runs need `IGNIT_BLENDER_AUTO_INSTALL=1` or an existing Blender.
Set `blender_version` in `[assets]` to choose a version, and `blender_path` to
choose a specific installation.

`cargo build` does not require Blender or any generated model files; only the
conversion step does.

## Runtime side

`ignit_procgeo` scenes can also declare optional physics per entity; see
[3D physics](../physics/3d.md) and [glTF physics](../physics/gltf-and-vrm.md) for
how imported or authored colliders map into the engine.
