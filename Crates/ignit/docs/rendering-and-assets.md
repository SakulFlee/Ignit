# Rendering and assets

Rendering is descriptor-driven. A component or resource describes what you want,
a realization system turns it into GPU resources, and the renderer draws cached
state. This keeps the ECS free of `wgpu` handles and lets descriptors change at
runtime without rebuilding the world.

## Descriptors and realization

| Descriptor | Component/resource | Dirty flag |
|------------|--------------------|------------|
| `CameraDescriptor` | component, selected by `ActiveCamera` | `CameraDirty` |
| `ModelDescriptor` + `ModelInstances` | component | `ModelDirty` |
| `LightDescriptor` | component | `LightDirty` |
| `WorldEnvironmentDescriptor` | `EnvironmentDescriptorResource` | replaced resource |

A new entity is realized before the first frame it is visible. After that,
mutate the component with `Commands` or directly, then set the dirty flag so the
realization system rebuilds the GPU side. Mesh, material, and descriptor caches
are keyed by descriptor and shared across entities, so two identical models cost
one upload.

3D models are drawn from `ModelInstances`, not from `Position` alone. Add an
instance for each transform, set one as the selected instance (the lowest ULID
by default, or `ModelInstanceSelector3D`), and change the instance to move the
model.

## Cameras and projection

`CameraDescriptor` carries field of view, near/far planes, aspect, and whether
the projection is perspective or orthographic. The runtime sets the aspect from
the surface or the docked scene viewport each redraw. `Camera2DComponent` with
`ActiveCamera2D` drives the 2D path instead.

```rust
use ignit::app::RenderSettings;
use ignit::renderer::AntiAliasing;

let mut settings = RenderSettings::default();
settings.anti_aliasing = AntiAliasing::Smaa;
settings.exposure = 1.2;
```

`AppSettings` seeds the runtime settings at startup; `RenderSettings` is the live
ECS resource that the redraw applies, so changing it takes effect on the next
frame.

Anti-aliasing options are `Off`, `Fxaa`, `Smaa` (SMAA 1x), and `Taa`. SMAA
quality comes from `RenderSettings::smaa_quality`. TAA resolves HDR scene color
before tonemapping and has no per-object velocity buffer yet, so moving geometry
falls back to the depth/discard path. 2D, UI, and text always render after the
post chain and stay sharp.

Other live controls in `RenderSettings` include render scale (with optional
adaptive scaling toward `target_fps`), bloom, light glare, contrast, dither, and
deferred opaque lighting. Use `debug_view` with `DebugView` to inspect render
stages; see the Rendering and Pipeline rows in the debug UI.

## Volumetric lighting

Volumetrics are opt-in through an ECS resource. When enabled, a compute pass
injects height fog, environment/sky radiance, and shadowed light scattering into
a froxel grid; a second pass pre-integrates each froxel column; a fullscreen pass
composites it after forward transparency and before tonemapping.

```rust
use ignit::ecs_bridge::VolumetricSettings;

let volumetric = VolumetricSettings {
    enabled: true,
    density: 0.02,
    ..Default::default()
};
```

## Overlays and render layers

Modules can register `LayerRenderer`s. A renderer either records into the main
scene encoder (`OverlaySubmission::MainEncoder`), records its own command buffer
merged into the scene submission (`MainSubmit`, used by UI), or submits
separately after the scene (`Owned`). Render layers pick where in the pass order
the overlay draws; the UI layer is `RenderLayer::UI`.

The UI stack installs its layer through `UiRenderModule`. Physics debug overlays
are separate modules (`PhysicsDebug2D`, `PhysicsDebug3D`), and
`ignit_debug_render` provides the generic line/overlay module.

## Assets

Every project owns its assets. There is no repository-wide asset root.

- `Assets/Sources/` holds authoring inputs (`.blend`, FBX, OBJ, glTF/GLB, DAE,
  STL, PLY, USD, ABC, X3D). It is excluded from Android and iOS bundles.
- `Assets/Models/` holds finished glTF. Files that need no conversion live here
  directly.
- `ignit convert` exports `Assets/Sources/` to `Assets/Models/`, choosing GLB by
  default. `ignit build` and `ignit run` convert stale inputs first; pass
  `--skip-assets` to bypass.

`FileManager` is the cross-platform I/O facade. `FileManager::global()` reads
from `Assets/` on desktop, the APK on Android, and the bundle on iOS. Use its
`*_asset_*` methods for read-only game data and its storage/cache methods for
writes; writes never go into the asset directory.

Runtime imports go through `ImportQueueResource`. The importer owns a rayon pool
and reports results through the ECS; models, cameras, lights, and animation
clips arrive as entities when the import completes.

```rust
use ignit::importer::{GltfImport, ImportTask};

let task = ImportTask::Gltf {
    file_path: "Models/Helmet.glb".into(),
    task: GltfImport::WholeFile,
};
# let _ = task;
```

`GltfPlaced` additionally composes scene-space placements under each imported
model instance, which is how the all-in-one scene places two helmet instances
and three Fox variants from one file. Imported skins and clips become
`AnimationClips`; `AnimationPlayer::crossfade` blends between them.

## Debugging the frame

The debug UI exposes the Performance, ECS, Console, Rendering, Animation, and
Pipeline panels. The Pipeline panel shows a live atlas of every render stage with
GPU timings, channel blending, exposure, and bloom-mip/volume-slice/shadow-layer
selection. See [`docs/rendering/debug-views.md`](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/docs/rendering/debug-views.md)
for the stage list and limitations.
