# Clouds

Ignit has one cloud model: a raymarched volumetric slab rendered by a
dedicated full-screen pass, with thickness, sun self-shadowing, temporal
reprojection, and cloud shadows on scene geometry.

Clouds are controlled by `CloudLayerParameters`, `CloudSettings`, and
`CloudMode`, and edited from the Rendering panel's **Clouds** section.

| Piece | File |
|-------|------|
| Parameters | `Crates/world_environment/src/descriptor.rs` (`CloudLayerParameters`) |
| Runtime resource | `Crates/ecs_bridge/src/resources.rs` (`CloudSettings`, `CloudMode`, `CloudQuality`) |
| Raymarch shader | `Crates/renderer/src/clouds.wgsl` |
| Raymarch composite | `Crates/renderer/src/cloud_composite.wgsl` |
| Raymarch renderer | `Crates/renderer/src/clouds.rs` |
| Controls | Rendering panel, "Clouds" section |

## Enabling clouds

Clouds require a generated sky environment for their sun direction and palette.
Insert the runtime resource to opt in:

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ecs_bridge::CloudSettings;

let mut ecs = World::new();
ecs.insert_resource(CloudSettings::default());
```

`CloudSettings::default()` is `CloudMode::Volume` with a light scattered deck.
`CloudMode::Off` skips the cloud pass while keeping the authored layer, so the
Debug UI's mode switch restores the previous look when turned back on.

The generated sky itself is cloudless: the skybox and IBL cubes no longer bake
an analytic deck. The volumetric pass composites clouds over the sky and
scene.

## Renderer integration

`RenderScene::from_world` extracts a `VolumetricClouds` snapshot from
`CloudSettings`, the last generated-sky descriptor, and any `SkyClock` drift.
The main frame graph then adds two passes before bloom and tonemapping:

1. `clouds` — full-screen raymarch. It reads scene depth and writes a
   ping-pong cloud history target (`rgb` = premultiplied in-scattering,
   `a` = transmittance), a depth history mirror, and a cloud-shadow target.
2. `cloud-composite` — multiplies the pre-cloud HDR scene color by the cloud
   shadow, then composites `scene * transmittance + radiance` into
   `SceneColorClouds`. Bloom, TAA, debug views, and the tonemap consume that
   result. If screen-space reflections are active, the cloud composite runs
   after the reflection composite so reflections never sample a cloud-shadowed
   color for their deferred-delta test.

The raymarch intersects the cloud slab along each view ray, clamps the exit
distance to the scene depth, and marches front-to-back with a per-pixel,
per-frame jittered start. At each sample it evaluates a 4-octave 2D footprint
fBm warped slightly with height and shaped by a base/top vertical profile. The
fBm is read from a precomputed 512² tileable two-band noise texture (two
octaves per channel) combined with the layer's `detail` weight, which avoids
sixteen hashes per sample. A precomputed 256×256 tileable R8 height field,
sampled with repeat/linear filtering and advected with the same offset and
drift as the footprint, varies each column's local cloud top between 35% and
100% of `thickness`, so cloud tops rise and fall instead of forming a flat
slab. Lighting combines a short secondary march toward the sun
(Beer-Lambert self-shadowing with 1–4 samples depending on quality), a
normalized Henyey-Greenstein phase term, the day/twilight sky palette as
ambient fill, and the layer's lit/shadow colours and `sun_strength`.
Extinction is proportional to `density` and the view step length, so the slab
thickness and feature scale have physical meaning.

Cloud shadows are evaluated in the same pass for pixels with geometry depth:
the surface world position is reconstructed from depth and a 4-sample ray is
marched toward the sun through the slab. `shadow_strength` blends the resulting
attenuation with `1.0`. A small compute resolve copies the per-pixel shadow
transmittance into a storage buffer bound by the world bind group and sampled
by PBR forward and deferred lighting at the pixel being shaded. The factor
multiplies **only directional-light contributions**, so overcast clouds dim the
sun while point lights, spot lights, and ambient/IBL lighting keep working. The
buffer is consumed on the following frame, giving a one-frame lag that is
imperceptible for cloud drift. Planar reflection, reflection-probe, and
inactive-cloud views bind a 1×1 unshadowed fallback buffer.

## Temporal reprojection

With `temporal_history` enabled (on by default), each frame reprojects the
previous cloud result into the current view using the current depth buffer and
the previous unjittered view-projection. The stored depth history rejects
samples that land on a different surface, and the new frame is blended at 10%
weight. History is invalidated when clouds are disabled, on resize, on a large
camera cut, on a significant layer/quality edit, or whenever temporal history
is turned off. Sun/palette animation and wind drift are intentionally allowed
to accumulate in history rather than resetting it every frame.

## Quality and cost

`CloudQuality` selects the view-march and light-march step counts:

| Quality | View steps | Light steps |
|---------|------------|-------------|
| `Low` | 16 | 2 |
| `Medium` (default) | 32 | 3 |
| `High` | 48 | 4 |
| `Mobile` | 12 | 1 |

The pass is full-resolution and evaluates up to four fBm octaves per view
sample from the precomputed noise texture, plus a cheaper two-octave density
in light and shadow marches. The height field is a single hardware-filtered
texture fetch rather than extra procedural octaves, so height variation stays
cheap. The temporal blend hides the low-step jitter in stills and slow camera
motion; use `Low` or `Mobile` on integrated GPUs, or drop the render scale.

Cloud edits update the renderer pass immediately; they no longer invalidate or
rebuild the generated-sky IBL cubes.

## What the parameters mean

| Field | Meaning |
|-------|---------|
| `coverage` | Fraction of the slab that has cloud. `0` is clear, `1` is overcast. |
| `softness` | Width of the cloud edges in noise space. |
| `density` | Peak optical density of the layer. |
| `scale` | Horizontal cloud feature size: one noise cell spans `1 / scale` metres. |
| `altitude` | Cloud base height in world-space Y metres. |
| `thickness` | Volumetric slab thickness in metres. |
| `offset` | Static pattern offset in noise space, for art direction. |
| `wind_speed` / `wind_direction` | Drift speed in metres per second at the slab and its direction in radians. `0` freezes the clouds. |
| `detail` | Weight of the two high-frequency octaves. |
| `lit_color` / `shadow_color` | HDR linear colours of the sun-lit and shaded side. |
| `sun_strength` | Direct sun contribution on the lit side. |
| `quality` | Raymarch step tier (`Low`, `Medium`, `High`, `Mobile`). |
| `temporal_history` | Blend raymarched clouds with reprojected history when valid. |
| `shadow_strength` | Strength of cloud shadows on directional sunlight, `0..=1`. |

## Motion

The layer scrolls while the sky clock runs. The CPU integrates the layer's
wind velocity into an accumulated drift (`SkyClock::cloud_drift`) and the
raymarched pass reads it directly. Changing the wind speed therefore changes
only future motion instead of teleporting the clouds. The Rendering panel
exposes `0..1000 m/s` with a `40 m/s` default; lower values are a slow drift and
the upper range is a brisk scroll. The noise field itself is fixed, so cloud
shapes change by advection as the slab passes over them rather than morphing or
popping in place. `Wind speed = 0` freezes the clouds completely; pausing the
sky clock freezes them with the sun and stars. Setting the clock speed to zero
keeps the sun fixed while the clouds keep drifting.

## Known limits

- The skybox, specular IBL, reflection probe, and planar reflection passes do
  not yet raymarch the cloud layer; the main view is the cloud pass.
- Cloud lighting uses the active generated-sky parameters. Non-generated
  environments (for example an HDRI) skip the pass.
- Cloud shadows attenuate directional lights only, using the previous frame's
  screen-space shadow buffer. They do not darken point/spot lights or ambient
  IBL, do not affect planar reflections or the reflection probe (those bind an
  unshadowed fallback), and custom shaders that bypass the PBR world bindings
  are unaffected.
- The volumetric slab uses a 2D plane-projected footprint fBm plus a tiling 2D
  height field for local top variation, not a full 3D density volume; it
  supports fly-through, thickness and rolling cloud tops, but not full 3D
  overhangs or cauliflower erosion.
- Aerosol/haze, god rays, and multi-scattering diffusion are not modeled; the
  in-scattering is single-scattered with an ambient sky fill.
