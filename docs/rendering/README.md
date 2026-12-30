# Rendering overview

Rendering in Ignit is descriptor-driven. A component or resource describes what
you want, a realization system turns it into GPU resources when needed, and the
renderer draws the cached state. The ECS stays free of `wgpu` handles, and
descriptors can change at runtime without rebuilding the world.

The full explanation of this pattern is in
[Descriptors and realization](../concepts/descriptors.md). This page is the quick
tour of the rendering features built on it.

## The main ingredients

| Descriptor | Stored as | Dirty flag | Draws |
|------------|-----------|------------|-------|
| `CameraDescriptor` | component, selected by `ActiveCamera` | `CameraDirty` | The active 3D view |
| `ModelDescriptor` + `ModelInstances` | components | `ModelDirty` | Meshes and materials |
| `LightDescriptor` | component | `LightDirty` | Directional, point, and spot lights |
| `WorldEnvironmentDescriptor` | `EnvironmentDescriptorResource` | replacing the resource | Skybox, image-based lighting, and BRDF data |

A new entity is realized before the first frame it is visible. After that,
change the component and set its dirty flag so the next realization picks it up.
Mesh, material, and descriptor caches are keyed by descriptor and shared across
entities, so identical models cost one upload.

3D models move through `ModelInstances`, not `Position` alone. Add an instance
for each transform, pick one as the selected instance (the lowest ULID by
default, or `ModelInstanceSelector3D`), and mark `ModelDirty` when it changes.
An entity in a transform hierarchy or attachment composes its computed
`GlobalTransform` with every instance placement before realization.

## Cameras and live settings

`CameraDescriptor` carries field of view, near/far planes, aspect, and whether
the projection is perspective or orthographic. The runtime updates the aspect
from the surface or the docked scene viewport each redraw. The 2D path uses
`Camera2DComponent` and `ActiveCamera2D` instead.

`AppSettings` seeds the runtime at startup; `RenderSettings` is the live ECS
resource applied before each redraw:

```rust
# extern crate ignit;
use ignit::app::RenderSettings;
use ignit::renderer::AntiAliasing;

let mut settings = RenderSettings::default();
settings.anti_aliasing = AntiAliasing::Smaa;
settings.exposure = 1.2;
```

`RenderSettings` also exposes render scale and adaptive scaling, bloom, light
glare, contrast, dither, deferred opaque lighting, and debug-view controls.
The debug UI's Rendering and Pipeline panels edit the same resource.

## Visual features

Each feature below has an overview here and a deep dive for the exact pipeline
and limits:

- **Anti-aliasing** — FXAA is the default; SMAA 1x adds higher-quality spatial
  edges; TAA resolves HDR scene color with camera jitter and history. 2D, UI,
  and text always render after the post chain and stay sharp.
  [Read more](anti-aliasing.md).
- **Reflections** — screen-space reflections replace the specular IBL term on
  polished deferred surfaces; an optional planar pass mirrors up to four planes
  for off-screen reflections. [Read more](reflections.md).
- **Clouds** — an analytic deck in the generated sky, or a raymarched
  volumetric slab with thickness, self-shadowing, temporal reprojection, and
  cloud shadows on geometry. [Read more](clouds.md).
- **Volumetric lighting** — opt-in through the `VolumetricSettings` resource:
  height fog, environment radiance, and shadowed light scattering in a froxel
  grid. [ECS resource type](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.VolumetricSettings.html).
- **Compressed textures** — load BC1/BC3/BC5/BC7 `.dds` files directly, with a
  clean fallback when an adapter does not support them.
  [Read more](compressed-textures.md).
- **Particles** — CPU-simulated emitters pack a canonical GPU instance stream
  drawn by the 3D scene pass and the 2D world layer, with curves, bursts,
  atlases, blend modes, stretch billboards, and analytic/external collisions.
  [Read more](particles.md).
- **Light glare and bloom** — glare renders positional light diffraction and
  halos; bloom blurs bright HDR light. Both are controlled by `RenderSettings`.
- **Shadows** — cascaded directional shadow maps and point-light cube faces,
  regenerated when lights and casters change. Directional cascades snap to
  whole shadow texels and blend into their neighbours; spot, directional, and
  point shadows use deterministic PCF kernels selected by `ShadowPcf` (1, 4, 9
  or 16 taps, default 16). The Rendering panel exposes the same PCF choice.

## Overlays and render layers

Modules can register `LayerRenderer`s. A renderer either records into the main
scene encoder (`OverlaySubmission::MainEncoder`), records its own command buffer
merged into the scene submission (`MainSubmission`, used by UI), or submits
separately after the scene (`OverlaySubmission::Owned`). Render layers pick
where in the pass order the overlay draws; UI uses `RenderLayer::UI`.

The UI installs its layer through `UiRenderModule`. Physics debug overlays are
separate modules, and `ignit_debug_render` provides the generic line overlay.
See [Custom overlays and render layers](../extending/overlays.md).

## Debugging the frame

The debug UI exposes Performance, ECS, Console, Rendering, Animation, Audio,
and Pipeline panels. The Pipeline panel shows a live atlas of every render
stage with GPU timings, channel blending, exposure, and bloom/volume/shadow
selection. [Debug views](debug-views.md) lists the stages and limitations.

## Assets and animation

Rendering consumes geometry and materials from procedural builders, runtime
glTF imports, and texture descriptors. The content pipeline is covered in
[Assets and the content pipeline](../concepts/assets.md); imported skins and
clips animate through `AnimationPlayer` and CPU skinning during redraw.
