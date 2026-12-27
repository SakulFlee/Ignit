# Clouds

Ignit has two cloud tiers that share the same layer parameters and runtime
settings:

- **Sky** — the original low-cost analytic, plane-projected deck evaluated by
  the generated-sky shader.
- **Volume** — a raymarched cloud slab rendered by a dedicated full-screen
  pass, with thickness, sun self-shadowing, temporal reprojection, and cloud
  shadows on scene geometry.

Both tiers are driven by `CloudLayerParameters`, `CloudSettings`, and
`CloudMode`, and both are controlled from the Rendering panel's **Clouds**
section.

| Piece | File |
|-------|------|
| Parameters | `Crates/world_environment/src/descriptor.rs` (`CloudLayerParameters`) |
| Runtime resource | `Crates/ecs_bridge/src/resources.rs` (`CloudSettings`, `CloudMode`, `CloudQuality`) |
| Analytic shader | `Crates/world_environment/src/sky_common.wgsl` |
| Material-shader mirror | `Crates/shader_engine/src/wgsl/sky_color.wgsl` |
| Raymarch shader | `Crates/renderer/src/clouds.wgsl` |
| Raymarch composite | `Crates/renderer/src/cloud_composite.wgsl` |
| Raymarch renderer | `Crates/renderer/src/clouds.rs` |
| Live apply | `Crates/app/src/systems/realize.rs` (`with_clouds`) |
| Controls | Rendering panel, "Clouds" section |

## The analytic tier (`CloudMode::Sky`)

The deck is evaluated by the same `cloud_layer` function in three places, so
the sky you see, the reflections in the specular IBL cube, and the ambient
light from the diffuse cube always describe the same weather. It is a
plane-projected 2D fBm deck with a cheap directional self-shadow
approximation.

It is part of `GeneratedSkyParameters::clouds` and defaults to disabled
(`coverage = 0`), so existing scenes keep their clear sky. Inserting the
runtime resource opts in:

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ecs_bridge::CloudSettings;

let mut ecs = World::new();
ecs.insert_resource(CloudSettings::default());
```

`CloudSettings::default()` is `CloudMode::Sky` with a light scattered deck.
`CloudMode::Off` keeps the authored colours but sets coverage to zero, so the
Debug UI's mode switch restores the previous look when turned back on.

When the resource is present it overrides the deck authored in the environment
descriptor. Live edits re-realize the generated environment once the settings
have been stable for six frames, so the skybox, the analytic diffuse cube and
the specular reflections update together without rebuilding the IBL on every
slider event. Switching to a mode with no analytic deck (`Volume` or `Off`)
applies immediately so the visible skybox never overlaps the raymarched
clouds. Animated (dynamic) skies keep using
`update_sky_parameters_with_cloud_drift` between edits; the accumulated drift
scrolls the deck while the per-frame sun animation stays cheap.

### Analytic deck limits

- No thickness, no fly-through, no cloud shadows, no god rays.
- The deck is plane-projected with `t = (altitude - camera.y) / D.y`, which is
  two-sided. Looking down from above renders it as a flat sheet.
- The analytic diffuse pass uses an average deck radiance, so cloud motion does
  not change the ambient light per frame; the skybox and the analytic specular
  reflection path show the motion.
- The IBL cube is generated as if viewed from the world origin. A camera far
  from the origin sees the deck shifted relative to the skybox; this is
  intentional because the cube is sampled as if at infinity.

## The raymarched tier (`CloudMode::Volume`)

Select `Volume` to replace the analytic deck with the volumetric pass:

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ecs_bridge::{CloudMode, CloudSettings};

let mut ecs = World::new();
ecs.insert_resource(CloudSettings {
    mode: CloudMode::Volume,
    ..CloudSettings::default()
});
```

In `Volume` mode `CloudSettings::resolved_layer()` clears the generated sky's
analytic coverage so the skybox and IBL are cloudless, while the renderer pass
raymarches `CloudSettings::layer` as a finite slab from `altitude` to
`altitude + thickness`. The sky palette, exposure, sun direction, and sun tint
come from the active generated-sky parameters, so the clouds track the time of
day. Non-generated environments (for example an HDRI) skip the pass because
they do not carry generated-sky lighting parameters.

### Renderer integration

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
fBm warped slightly with height and shaped by a base/top vertical profile. A
precomputed 256×256 tileable R8 height field, sampled with repeat/linear
filtering and advected with the same offset and drift as the footprint, varies
each column's local cloud top between 35% and 100% of `thickness`, so cloud
tops rise and fall instead of forming a flat slab. Lighting combines
a short secondary march toward the sun (Beer-Lambert self-shadowing with 1–4
samples depending on quality), a normalized Henyey-Greenstein phase term, the
day/twilight sky palette as ambient fill, and the layer's lit/shadow colours
and `sun_strength`. Extinction is proportional to `density` and the view step
length, so the slab thickness and feature scale have physical meaning.

Cloud shadows are evaluated in the same pass for pixels with geometry depth:
the surface world position is reconstructed from depth and a 4-sample ray is
marched toward the sun through the slab. `shadow_strength` blends the resulting
attenuation with `1.0`. A small compute resolve copies the per-pixel shadow
transmittance into a storage buffer that is bound by the world bind group and
sampled by PBR forward and deferred lighting at the pixel being shaded. The
factor multiplies **only directional-light contributions**, so overcast clouds
dim the sun while point lights, spot lights, and ambient/IBL lighting keep
working. The buffer is consumed on the following frame, giving a one-frame lag
that is imperceptible for cloud drift. Planar reflection, reflection-probe, and
inactive-cloud views bind a 1×1 unshadowed fallback buffer.

### Temporal reprojection

With `temporal_history` enabled (on by default), each frame reprojects the
previous cloud result into the current view using the current depth buffer and
the previous unjittered view-projection. The stored depth history rejects
samples that land on a different surface, and the new frame is blended at 10%
weight. History is invalidated when clouds are disabled, on resize, on a large
camera cut, on a significant layer/quality edit, or whenever temporal history
is turned off. Sun/palette animation and wind drift are intentionally allowed
to accumulate in history rather than resetting it every frame.

### Quality and cost

`CloudQuality` selects the view-march and light-march step counts:

| Quality | View steps | Light steps |
|---------|------------|-------------|
| `Low` | 16 | 2 |
| `Medium` (default) | 32 | 3 |
| `High` | 48 | 4 |
| `Mobile` | 12 | 1 |

The pass is full-resolution and evaluates up to four fBm octaves per view
sample plus a cheaper two-octave density in light and shadow marches. The
height field is a single hardware-filtered texture fetch rather than extra
procedural octaves, so height variation stays cheap. The
temporal blend hides the low-step jitter in stills and slow camera motion; use
`Low` or `Mobile` on integrated GPUs, or drop the render scale. The analytic
skybox also evaluates two 4-octave fBm samples per pixel and generates its IBL
cubes from the same deck (specular cube regeneration is the expensive part for
dynamic skies because mip levels rotate one-per-update).

Volumetric-only edits (quality, temporal history, shadow strength, thickness,
and any layer edit that does not change the sky-visible resolved layer) update
the renderer immediately without rebuilding IBL cubes. Switching between `Sky`
and `Volume` changes the resolved coverage and therefore re-realizes the
generated environment; clearing the deck when entering `Volume` applies on the
same frame, while restoring the analytic deck from `Volume` to `Sky` uses the
normal six-frame edit debounce.

## What the parameters mean

| Field | Meaning |
|-------|---------|
| `coverage` | Fraction of the deck that has cloud. `0` is clear, `1` is overcast. |
| `softness` | Width of the cloud edges in noise space. |
| `density` | Peak opacity/optical density of the layer. |
| `scale` | Horizontal cloud feature size: one noise cell spans `1 / scale` metres. |
| `altitude` | Cloud base height in world-space Y metres. |
| `thickness` | Volumetric slab thickness in metres; ignored by the analytic tier. |
| `offset` | Static pattern offset in noise space, for art direction. |
| `wind_speed` / `wind_direction` | Drift speed in metres per second at the deck and its direction in radians. `0` freezes the deck. |
| `detail` | Amplitude of the two high-frequency octaves. |
| `lit_color` / `shadow_color` | HDR linear colours of the sun-lit and shaded side. |
| `sun_strength` | Direct sun contribution on the lit side. |
| `quality` | Raymarch step tier (`Low`, `Medium`, `High`, `Mobile`). |
| `temporal_history` | Blend raymarched clouds with reprojected history when valid. |
| `shadow_strength` | Strength of cloud shadows on directional sunlight, `0..=1`. |

## Motion

The layer scrolls while the sky clock runs. The CPU integrates the layer's
wind velocity into an accumulated drift (`SkyClock::cloud_drift`) and writes it
into the `SkyParams` uniform for the analytic tier; the raymarched pass reads
the same accumulated drift directly. Changing the wind speed therefore changes
only future motion instead of teleporting the deck. The Rendering panel exposes
`0..1000 m/s` with a `40 m/s` default; lower values are a slow drift and the
upper range is a brisk scroll. The noise field itself is fixed, so cloud shapes
change by advection as the deck passes over them rather than morphing or
popping in place. `Wind speed = 0` freezes the deck completely; pausing the sky
clock freezes it with the sun and stars. Setting the clock speed to zero keeps
the sun fixed while the deck keeps drifting.

## Known limits

- The analytic tier's skybox/IBL deck and the raymarching tier are mutually
  exclusive: in `Volume` mode the generated sky is clear and the main-view
  cloud pass draws the clouds. The reflection probe, planar reflection passes,
  and sky-box reflections do not yet raymarch clouds.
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
- `material_shader_analytic.wgsl` predates the node-based analytic skybox and is
  kept for the shader validation test; it mirrors the analytic cloud blend.
