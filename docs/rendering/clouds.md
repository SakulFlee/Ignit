# Clouds

Ignit renders clouds as an analytic deck inside the generated time-of-day sky.
The deck is evaluated by the same `cloud_layer` function in three places, so the
sky you see, the reflections in the specular IBL cube, and the ambient light
from the diffuse cube always describe the same weather.

| Piece | File |
|-------|------|
| Parameters | `Crates/world_environment/src/descriptor.rs` (`CloudLayerParameters`) |
| Runtime resource | `Crates/ecs_bridge/src/resources.rs` (`CloudSettings`, `CloudMode`) |
| Shader | `Crates/world_environment/src/sky_common.wgsl` |
| Material-shader mirror | `Crates/shader_engine/src/wgsl/sky_color.wgsl` |
| Live apply | `Crates/app/src/systems/realize.rs` (`with_clouds`) |
| Controls | Rendering panel, "Clouds" section |

This is the low-cost tier: a plane-projected 2D fBm deck with a cheap
self-shadow approximation. A raymarched cloud volume with thickness, temporal
reprojection and cloud shadows is a planned but separate renderer pass, not
part of the sky shader.

## Enabling it

The deck is part of `GeneratedSkyParameters::clouds` and defaults to disabled,
so existing scenes keep their clear sky. Insert the runtime resource to opt in:

```rust
ecs.insert_resource(CloudSettings::default());
```

`CloudSettings::default()` is `CloudMode::Sky` with a light scattered deck.
`CloudMode::Off` keeps the authored colours but sets coverage to zero, so the
Debug UI's mode switch restores the previous look when turned back on.

When the resource is present it overrides the deck authored in the environment
descriptor. Live edits re-realize the generated environment once the settings
have been stable for six frames, so the skybox, the analytic diffuse cube and
the specular reflections update together without rebuilding the IBL on every
slider event. Animated (dynamic) skies keep using
`update_sky_parameters_with_cloud_drift` between edits; the accumulated drift
scrolls the deck while the per-frame sun animation stays cheap.

## What the parameters mean

| Field | Meaning |
|-------|---------|
| `coverage` | Fraction of the deck that has cloud. `0` is clear, `1` is overcast. |
| `softness` | Width of the cloud edges in noise space. |
| `density` | Peak opacity of the deck. |
| `scale` | Horizontal cloud feature size: one noise cell spans `1 / scale` metres. |
| `altitude` | Deck height in world-space Y metres; independent of the feature size. |
| `offset` | Static pattern offset in noise space, for art direction. |
| `wind_speed` / `wind_direction` | Drift speed in metres per second at the deck and its direction in radians. `0` freezes the deck. |
| `detail` | Amplitude of the two high-frequency octaves. |
| `lit_color` / `shadow_color` | HDR linear colours of the sun-lit and shaded side. |
| `sun_strength` | Direct sun contribution on the lit side. |

The deck is plane-projected with `t = (altitude - camera.y) / D.y`, which is
two-sided: the same deck is visible from below and from above. Looking down from
above it renders as a flat sheet, which is the intended low-end behaviour.

## Motion

The deck scrolls while the sky clock runs. The CPU integrates the layer's wind
velocity into an accumulated drift and writes it into the `SkyParams` uniform;
changing the wind speed therefore changes only future motion instead of
teleporting the deck. The Rendering panel exposes `0..1000 m/s` with a `40 m/s`
default; lower values are a slow drift and the upper range is a brisk scroll. The noise field itself is fixed, so cloud shapes change by
advection as the deck passes over them rather than morphing or popping in place.
`Wind speed = 0` freezes the deck completely; pausing the sky clock freezes it
with the sun and stars. Setting the clock speed to zero keeps the sun fixed
while the deck keeps drifting.

## Cost

The skybox evaluates two 4-octave fBm samples per pixel. The specular cube
generation pays the same cost per texel, but only when the sky is regenerated.
The analytic diffuse pass does not integrate the deck: `cloud_irradiance` folds
an average deck radiance into the quadrature result afterwards, so the per-texel
sky sample count is unchanged.

Dynamic skies regenerate the specular LoD 0 cube at their update rate, so a
dynamic sky with clouds is measurably heavier than a clear one. Static generated
skies pay the cost once at build time.

## Known limits

- No thickness, no fly-through, no cloud shadows, no god rays. Those need the
  raymarched pass.
- The analytic diffuse pass uses an average deck radiance, so cloud motion does
  not change the ambient light per frame; the skybox and the analytic specular
  reflection path show the motion.
- The IBL cube is generated as if viewed from the world origin. A camera far
  from the origin sees the deck shifted relative to the skybox; this is
  intentional because the cube is sampled as if at infinity.
- `material_shader_analytic.wgsl` predates the node-based analytic skybox and is
  kept for the shader validation test; it mirrors the cloud blend.
