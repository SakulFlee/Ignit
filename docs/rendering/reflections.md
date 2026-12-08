# Screen-space reflections

Ignit renders reflections of on-screen geometry on polished deferred surfaces
with screen-space ray marching (SSR). The feature replaces the image-based
specular term for a surface when a reflection ray hits rendered geometry, and
falls back to the environment reflection when it does not.

| Setting | Default | Notes |
|---------|---------|-------|
| `AppSettings::reflections_enabled` | `false` | Startup value, copied into `RenderSettings` |
| `AppSettings::reflection_intensity` | `1.0` | Scales the reflected contribution |
| `RenderSettings::reflections_enabled` | `false` | Live toggle used by the debug UI |
| `RenderSettings::reflection_intensity` | `1.0` | Live intensity |

The all-in-one example enables reflections on desktop and points them at the
polished marble hallway and R1 gallery floor (mirrored into R6). Walk into the
gallery and look down at the floor to see the objects and walls reflected;
Android and iOS start with the feature off and the Rendering panel can enable
it.

## Pipeline

Reflections only run for **deferred opaque** pixels. The passes are scheduled
between deferred lighting and forward/transparent geometry:

```
sky -> gbuffer -> light-culling -> deferred-lighting
    -> reflections             (full resolution, one ray per pixel)
    -> reflection-composite    (depth-aware 5-tap denoise)
    -> models (forward opaque) -> transparent -> bloom -> ... -> taa -> tonemap -> AA
```

Two targets are added while the feature is active:

- `ReflectionRaw`: full-resolution `Rgba16Float`; RGB is the reflection delta,
  alpha is the coverage weight.
- `SceneColorComposite`: full-resolution HDR copy of scene color plus the
  reflection delta. Forward opaque, transparent, bloom, TAA, the tonemap, and
  the scene-color debug view read this target instead of the deferred scene
  color.

The composite deliberately writes a fresh target instead of adding a signed
delta into scene color. The preferred scene-color format is
`Rg11b10Ufloat`, which cannot store a negative blend result, and a reflection
can be darker than the environment it replaces.

Running before forward opaque and transparent draws means a later draw always
covers a reflection correctly. The cost is that forward-only materials and
blended transparency are not themselves reflected.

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
  environment path, so the delta is the same specular term with the reflected
  radiance substituted in.
- The delta is clamped so a pixel can never lose more light than it has.

Consequently, changing a material's roughness or metallic value changes both
its environment and its screen-space reflection response with no extra
plumbing.

## Algorithm

`Crates/renderer/src/reflection_trace.wgsl` runs once per pixel:

1. Read depth and the G-buffer. Pixels with `gbuffer_emissive.a < 0.5` are not
   deferred and are skipped, as is the sky.
2. Rebuild the surface position, normal, `PBRData`, and the environment
   specular term the deferred pass would have applied.
3. March one mirror ray in world space. Step length starts at roughly 2 % of
   the starting view depth and grows by 1.18 per step.
4. Sample the depth buffer at each projected point and linearize it. A point
   behind a surface within `0.35` world units is a hit; a point more than that
   behind a surface stops the march so reflections cannot leak through walls.
   The far plane is treated as a miss and falls back to IBL.
5. Refine a hit with four bisection steps, then sample scene color bilinearly.
6. Fade the contribution near the screen edges and the maximum trace distance.
   Output `(delta, coverage)`.

`Crates/renderer/src/reflection_composite.wgsl` runs at full resolution and
weights a center tap plus four neighbours by both coverage and depth
similarity, which denoises the trace and prevents reflection
edges from bleeding across silhouettes.

## Debugging

- **Rendering panel**: "Screen-space reflections" and "Reflection intensity".
- **Debug view**: `DebugView::Reflections` ("Reflection coverage") shows the
  alpha coverage channel, so it is obvious which pixels produced a hit.
- **Timing**: the trace and composite are attributed to the `gpu reflections`
  stage in the Performance panel and the performance CSV.

## Known limits

- **Screen space**: geometry outside the view cannot be reflected. Those rays
  keep the environment reflection.
- **Deferred only**: disabling deferred rendering disables reflections.
- **Opaque only**: forward-only materials and blended transparency do not
  receive SSR and are not reflected by it.
- **No rough blur**: the reflected image is sharp; roughness fades the
  contribution out instead of blurring the local reflection. Surfaces between
  `0.12` and `0.45` blend toward the roughness-filtered environment map.
- **Single ray**: the trace marches one ray per pixel with no temporal
  accumulation, so thin highlights can show some stair-stepping.
- **One bounce**: reflections do not contain other reflections.
- **Cost**: the trace dominates; it is one ray with up to 32 depth fetches per
  pixel, plus two full-resolution HDR targets (the reflection buffer and the
  scene-color copy). The feature is opt-in for this reason, and disabled at
  startup on mobile.
