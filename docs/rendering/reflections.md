# Screen-space and planar reflections

Ignit renders reflections of on-screen geometry on polished deferred surfaces
with screen-space ray marching (SSR). The feature replaces the image-based
specular term for a surface when a reflection ray hits rendered geometry, and
falls back to the environment reflection when it does not.

Scenes with a large planar mirror (a polished floor is the common case) can
additionally request one offscreen mirrored view. Surfaces on that plane sample
the mirrored image instead of the screen-space trace, so their reflections keep
working when the reflected geometry is outside the camera frustum.

| Setting | Default | Notes |
|---------|---------|-------|
| `AppSettings::reflections_enabled` | `false` | Startup value, copied into `RenderSettings` |
| `AppSettings::reflection_intensity` | `1.0` | Scales the reflected contribution |
| `RenderSettings::reflections_enabled` | `false` | Live toggle used by the debug UI |
| `RenderSettings::reflection_intensity` | `1.0` | Live intensity |
| `PlanarReflectionSettings::enabled` | `false` | Opt-in ECS resource for the mirror pass |

The all-in-one example enables reflections on desktop and points them at the
polished marble hallway and R1 gallery floor (mirrored into R6). The same
scenario inserts a `PlanarReflectionSettings` resource for the `y = 0` floor
plane. Walk into the gallery and look down at the floor to see the objects and
walls reflected; Android and iOS start with the feature off and the Rendering
panel can enable it.

## Pipeline

Reflections only run for **deferred opaque** pixels. The passes are scheduled
after deferred lighting and after forward opaque and transparent geometry have
drawn, so reflection rays sample blended transparency and forward materials:

```
shadow -> prepare-world
    -> planar-reflection       (optional, full-resolution HDR mirror view)
    -> sky -> gbuffer -> light-culling -> deferred-lighting
    -> models (forward opaque) -> transparent
    -> glare                   (optional, main + planar half-resolution targets)
    -> reflections             (full resolution, one ray per pixel)
    -> reflection-composite    (scene color + delta)
    -> bloom -> ... -> taa -> tonemap -> AA
```

While SSR is active it adds these targets:

- `EnvironmentSpecular`: full-resolution `Rgba16Float`, written by deferred
  lighting. It is the exact specular IBL term (including occlusion and the
  ambient scale) that the deferred pass added to scene color.
- `ReflectionRaw`: full-resolution `Rgba16Float`; RGB is the reflection delta,
  alpha is the coverage weight.
- `SceneColorComposite`: full-resolution HDR copy of scene color plus the
  reflection delta. Forward opaque and transparent draw into the base scene
  color before the trace reads it; bloom, TAA, the tonemap, and the scene-color
  debug view read the composite target instead.

The screen-space trace subtracts the stored `EnvironmentSpecular` value instead
of re-evaluating the cubemap. That makes the replacement exact even when a bright
IBL sun or star moves between frames or is occluded in the reflected image;
recomputing the term from a slightly different direction or time used to leave a
dark disc behind. Because the stored term is full precision, the scene color it
is subtracted from must also be `Rgba16Float`; `Rg11b10Ufloat` quantizes the
moon and stars to a 6-bit mantissa and leaves a residual of the same shape.

Pixels on a planar reflector do **not** use that subtraction. Deferred lighting
scales its specular IBL by `1 - planar_weight` there, and the trace adds
`planar_weight` of the mirrored radiance directly. The final specular is
`(1 - w) · IBL + w · planar`, which avoids the quantization, widening and
alignment residuals that an exact subtraction leaves around bright lights.

The planar pass adds one more full-resolution HDR target (`PlanarReflection`)
that holds the scene rendered from the mirrored camera. The trace samples it for
pixels on the reflector plane. A half-resolution `PlanarGlare` target is
rendered with the mirrored view-projection and planar depth when positional
light glare is enabled, so planar samples include the reflected glare too.

When screen-space light glare is enabled, both the main half-resolution glare
target and the mirrored planar glare target are rendered before the trace. The
trace samples glare at each geometry hit (for SSR) or at the flipped planar
pixel (for planar reflectors) and adds that additive radiance to the sampled
scene color before the shared specular BRDF. This makes light halos and
diffraction stars visible in reflections without baking them into the G-buffer
or scene color.

The composite deliberately writes a fresh target instead of adding a signed
delta into scene color. The preferred scene-color format is
`Rg11b10Ufloat`, which cannot store a negative blend result, and a reflection
can be darker than the environment it replaces.

Running the trace after forward opaque and transparent draws means reflection
rays sample the complete scene color, including blended transparency and
forward-only materials. Those surfaces still do not receive reflections
themselves because only deferred opaque pixels are traced as reflectors.

## PBR integration

Reflectivity is not a separate material flag. The trace reconstructs the same
`PBRData` the deferred lighting pass used and reuses
`calculate_specular_ibl` from `Crates/shader_pbr/src/wgsl/calculate_specular_ibl.wgsl`:

- `roughness` gates SSR with a smooth fade from full strength at `0.12` to
  pure IBL at `0.45`, so matte walls and rough pedestals are untouched.
- `metallic` and `albedo` set `F0`; the shared Fresnel/BRDF-LUT term means
  metals reflect head-on while dielectrics (marble, tile, plastic) primarily
  reflect at grazing angles.
- `occlusion` and the global ambient scale are applied identically to the
  environment path. The deferred pass stores that exact term for screen-space
  reflections and the trace subtracts it. Planar pixels instead scale the IBL
  by `1 - planar_weight` and add the mirrored radiance, so the blend is exact
  without a subtraction.
- The SSR delta is clamped so a pixel can never lose more light than it has.

Consequently, changing a material's roughness or metallic value changes both
its environment and its screen-space reflection response with no extra
plumbing.

## Dynamic generated sky

The analytic skybox evaluates `sky_color` per pixel. For
`Generated { dynamic: true }` environments the reflected specular environment
uses an **upper-hemisphere star map** instead of a full cubemap. Only the
visible hemisphere is stored, so the texel budget is not spent on the ground.

- Map: equirectangular upper hemisphere, 4096×1024 on desktop / 2048×512 on
  mobile, `Rgba8Unorm`, six mips.
- Generation: 8×8 supersampled star cells plus a small Gaussian, once at
  environment creation.
- Sampling: `sample_environment_specular` reads the map with
  `uv = (atan2(z, x)/2π + 0.5, y)` and a roughness-derived mip. Directions below
  the horizon contribute no stars.
- The analytic skybox sums a 3×3×3 star-cell neighbourhood for the direct sky,
  so star halos are not clipped at cell boundaries.

The sky clock therefore only rewrites the `SkyParams` uniform and the small
diffuse cube. No full-size cubemap or specular mip level is regenerated while
the sun moves. Static generated skies and HDR file environments keep the full
cubemap path (`environment_mode == 0`).

Set `IGNIT_DUMP_SKY_STARS=1` to write the upper-hemisphere map to
`Logs/sky_stars.png` for debugging.

## Planar reflections

Insert a `PlanarReflectionSettings` resource to add a single mirror plane:

```rust
ecs.insert_resource(PlanarReflectionSettings {
    enabled: true,
    plane_point: [0.0, 0.0, 0.0], // a point on the floor
    plane_normal: [0.0, 1.0, 0.0], // points toward the reflective side
    plane_tolerance: 0.05,        // metres
});
```

When reflections are enabled, the renderer:

1. Mirrors the active camera across the plane and writes the mirrored view and
   projection into a second camera uniform buffer.
2. Renders the sky and every opaque model from that camera into
   `PlanarReflection`. The CPU instance cull set belongs to the main camera, so
   this pass draws all instances; otherwise off-screen reflected geometry would
   still be missing.
3. The trace detects pixels whose world position is within `plane_tolerance` of
   the plane and whose normal faces the same way as the plane. For those pixels
   it samples the mirrored target instead of marching.

Deferred lighting also receives the plane through the world bind group. Pixels
on the reflector use the exact plane normal for the IBL specular direction
instead of the octahedral G-buffer normal, whose quantization tilts `(0, 1, 0)`
by a fraction of a degree. Without that, the environment moon and stars are
subtracted a few pixels away from the planar reflection and leave a dark
residual of their shape.

`clip_x_flip` negates clip-space X in the mirrored projection. Mirroring the
camera reverses triangle winding, so without the flip the material cull modes
would draw the wrong faces. The flip makes the mirrored image horizontally
mirrored as well, and the trace compensates by reading the planar target at
`width - 1 - x`.

The planar branch still runs the same `calculate_specular_ibl` math, so
roughness, metallic, Fresnel, and occlusion behave exactly like the SSR path.
Deferred lighting removes `planar_weight` of the IBL specular and the trace adds
the same weight of the planar radiance, giving `(1 - w) · IBL + w · planar`.
Matte floors stay on their environment reflection because the roughness fade
weight is zero.

## Algorithm

`Crates/renderer/src/reflection_trace.wgsl` runs once per pixel:

1. Read depth and the G-buffer. Pixels with `gbuffer_emissive.a < 0.5` are not
   deferred and are skipped, as is the sky.
2. Rebuild the surface position, normal, and `PBRData`, then read the stored
   `EnvironmentSpecular` value for this pixel.
3. If planar reflections are active and the surface lies on the reflector plane
   with a matching normal, sample the mirrored target and emit the same
   `(delta, coverage)` result. Otherwise continue with the screen-space path.
4. March one mirror ray in world space. Step length starts at roughly 2 % of
   the starting view depth and grows by 1.12 per step, up to 48 steps.
5. Sample the depth buffer at each projected point and linearize it. A ray
   counts as a hit only when it crosses from in front of the visible surface
   into the surface thickness shell; the crossing is bisected so a coarse step
   cannot miss it. Depth discontinuities at foreground silhouettes are not
   treated as crossings, so a ray passing behind an on-screen object cannot
   latch onto its edge. Far-plane samples are treated as sky and use the
   rendered skybox from scene color when the ray stays on screen, which keeps
   sky reflections at full resolution instead of the environment cube's mips.
6. Refine a hit with six bisection steps, then sample scene color bilinearly.
7. Fade the contribution at the maximum trace distance (sky hits skip it). The
   reflection ends at the real hit boundary; the screen edge is a hard limit, so
   there is no screen-fixed border mask. Output `(delta, coverage)`.

`Crates/renderer/src/reflection_composite.wgsl` copies the full-resolution
scene color and adds the reflection delta 1:1.

## Debugging

- **Rendering panel**: "Screen-space reflections" and "Reflection intensity".
- **Pipeline panel**: stage tiles for reflection coverage, the signed
  reflection delta, the stored environment-specular term, and the planar
  reflection buffer. The scene-color tile is the post-composite HDR target.
- **Debug view**: `DebugView::Reflections` ("Reflection coverage") shows the
  alpha coverage channel, so it is obvious which pixels produced a hit.
  `DebugView::ReflectionDelta` shows the signed change around mid-grey, and
  `DebugView::EnvironmentSpecular` shows the exact IBL term the trace replaces.
- **Timing**: the trace and composite are attributed to the `gpu reflections`
  stage in the Performance panel, the Pipeline panel, and the performance CSV.

## Known limits

- **Screen space**: geometry outside the view cannot be reflected by the
  screen-space trace. Those rays keep the environment reflection; on-screen sky
  directions use the rendered skybox, and off-screen sky uses the environment
  cubemap. The planar pass removes this limit for surfaces on its plane. A flat
  mirror facing the camera mostly reflects the room behind the viewer, and a
  polished sphere reflects mostly directions behind or occluded from the
  current view, so those shapes legitimately show more environment fallback
  than vertical or sideways-facing surfaces.
- **One planar plane**: `PlanarReflectionSettings` describes a single plane. Use
  the screen-space trace for any other reflective surfaces.
- **No plane clipping**: the mirror pass does not clip geometry below the
  reflector plane, so the scene should stay above it. The reflector itself must
  be single-sided with its visible side facing the reflective side; otherwise
  the mirrored camera sees it and it occludes the reflection.
- **Planar cost**: the planar pass renders every model a second time at full
  render resolution into an HDR target and adds a half-resolution planar glare
  target when light glare is on. It is opt-in and desktop-only in the example
  for that reason.
- **Deferred only**: disabling deferred rendering disables reflections.
- **Deferred reflectors only**: forward-only materials and blended transparency
  are sampled by reflection rays, but do not receive SSR themselves. The
  planar pass also draws transparent geometry into its mirrored target.
- **No rough blur**: the reflected image is sharp; roughness fades the
  contribution out instead of blurring the local reflection. Surfaces between
  `0.12` and `0.45` blend toward the roughness-filtered environment map.
- **Single ray**: the trace marches one ray per pixel with no temporal
  accumulation, so thin highlights can show some stair-stepping.
- **One bounce**: reflections do not contain other reflections. Bloom and
  tonemapping are also not reflected; only scene color and screen-space light
  glare feed the reflection radiance.
- **Cost**: the trace dominates; it is one ray with up to 48 depth fetches per
  pixel, plus three full-resolution HDR targets (the environment-specular copy,
  the reflection buffer, and the scene-color copy). The feature is opt-in for
  this reason, and disabled at startup on mobile. The example's dynamic sky cube is 512 on desktop and 256 on mobile
  with 3 specular mips; the larger cube is the fallback quality for off-screen
  sky reflections.
