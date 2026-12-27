# Screen-space and planar reflections

Ignit renders reflections of on-screen geometry on polished deferred surfaces
with screen-space ray marching (SSR). The feature replaces the image-based
specular term for a surface when a reflection ray hits rendered geometry, and
falls back to the environment reflection when it does not.

Scenes with planar mirrors (a polished floor is the common case) can
additionally request up to four offscreen mirrored views. Surfaces on each
plane sample that plane's mirrored image instead of the screen-space trace, so
their reflections keep working when the reflected geometry is outside the
camera frustum or behind the viewer.

| Setting | Default | Notes |
|---------|---------|-------|
| `AppSettings::reflections_enabled` | `false` | Startup value, copied into `RenderSettings` |
| `AppSettings::reflection_intensity` | `1.0` | Scales the reflected contribution |
| `RenderSettings::reflections_enabled` | `false` | Live toggle used by the debug UI |
| `RenderSettings::reflection_intensity` | `1.0` | Live intensity |
| `PlanarReflectionSettings::enabled` | `false` | Opt-in ECS resource for the mirror passes |
| `PlanarReflectionSettings::extra_planes` | empty | Additional planes, up to four total |

The all-in-one example enables reflections on desktop and points them at the
polished marble hallway and R1 gallery floor (mirrored into R6), plus the
vertical platinum mirror panel in R4. The same scenario inserts a
`PlanarReflectionSettings` resource for the `y = 0` floor plane and the vertical
panel. Walk into the gallery and look down at the floor or at the panel to see
the objects and walls reflected; Android and iOS start with the feature off and
the Rendering panel can enable it.

## Pipeline

Reflections only run for **deferred opaque** pixels. The passes are scheduled
after deferred lighting and after forward opaque and transparent geometry have
drawn, so reflection rays sample blended transparency and forward materials:

```text
shadow -> prepare-world
    -> planar-reflection       (optional, layered full-resolution HDR mirror views)
    -> sky -> gbuffer -> backface-depth (opaque back faces for SSR thickness)
    -> light-culling -> deferred-lighting
    -> models (forward opaque) -> transparent
    -> reflection-probe        (optional, camera-centered scene cube + mips)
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
- `DeferredSceneColor`: full-resolution snapshot of scene color taken
  immediately after deferred lighting. The composite compares the final scene
  color against this snapshot and skips the reflection delta on pixels changed
  by forward opaque, transparent, or billboard draws, so those surfaces never
  receive a deferred reflector's reflection even when they do not write depth.
- `ReflectionProbe`: a persistent 512² six-face scene cube map rendered from the
  active camera position, plus a seven-level box-filtered mip chain. It captures
  sky, opaque models, and transparent geometry; the trace samples it whenever a
  screen-space ray leaves the view or points behind the camera.
- `PlanarReflection`: one full-resolution HDR layer per active planar reflector,
  rendered from the camera mirrored across that plane. Layer 0 is the primary
  reflector; additional layers hold the other configured planes.
- `ReflectionBackfaceDepth`: full-resolution `Depth32Float` target holding the
  far face of closed opaque deferred geometry. It is cleared to the far plane,
  drawn with the inverted material cull mode after the G-buffer, then copied
  into a 256-byte-row-aligned storage buffer for the trace. A pixel with a
  back-face sample spans the depth interval from its visible front depth to its
  back-face depth. Single-sided geometry, non-deferred models, and masked or
  blended materials have no entry here and keep the bounded surface-thickness
  shell. Models whose instance bounds enclose the active camera (the
  first-person player capsule) are skipped so their inward faces do not cover
  every screen pixel with a nearer depth.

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

The reflection probe is captured from the active camera position before the
trace. Its six faces are rendered with proper (non-mirrored) 90° cameras into
a layered `texture_2d_array` target, then downsampled into mip levels. Each
face is frustum-culled and compacted independently so a face only draws models
inside its 90° cone. Probe faces use a 0.01 m near plane instead of the main
camera's near plane, so a camera backed close to a wall still captures the wall
in the face pointing at it instead of clipping through into the next room.
The trace maps a world reflection direction into the same face orientation and
derives its mip level from the screen-space derivative of that direction rather
than from the piecewise face UVs, so face seams and highly curved mirrors stay
smooth instead of aliasing or blurring into spikes.
Because the probe renders forward sky and model passes, it also includes
blended transparency and rooms that are off-screen behind the viewer.

Probe captures are adaptive. A camera position or projection change recaptures
every frame; a stationary camera recaptures every other frame when scene
instance data, lights, or environment state change, and every fourth frame for
an otherwise static scene to pick up skinned animation and dynamic sky updates.
Camera rotation alone reuses the capture because the six cube faces depend only
on the capture position.

When a trace ray hits on-screen geometry, the full-resolution screen-space
sample wins. When it leaves the view or points behind the camera, the probe
radiance replaces the sky-only environment fallback. The probe renders only sky
and model passes, so volumetric fog, screen-space light glare, and overlays are
not present in probe fallback; glare is still added to on-screen SSR and planar
hits. Screen-space and probe reflections sample scene radiance at full
intensity so metallic reflections are not darkened a second time by the global
`AMBIENT_INTENSITY` factor. Dielectric planar reflectors keep that ambient scale
because the mirrored target contains already lit metallic objects; adding them
at full intensity overpowers the floor diffuse and tints contact shadows.
Metallic planar reflectors show full scene radiance.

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
- `occlusion` is applied identically to the environment path. The deferred pass
  stores the exact ambient-scaled environment specular term, and the trace
  subtracts it when replacing IBL with scene radiance. SSR hits and probe
  fallback sample already lit radiance directly, while dielectric planar pixels
  scale the mirrored radiance by `AMBIENT_INTENSITY` like the IBL term they
  blend against (metallic planar pixels use full radiance). Planar pixels scale
  the IBL by `1 - planar_weight` and add the mirrored radiance, so the blend is
  exact without a subtraction.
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

Insert a `PlanarReflectionSettings` resource to add a primary mirror plane and
optional additional planes (up to four total):

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ecs_bridge::{PlanarReflectionPlane, PlanarReflectionSettings};

let mut ecs = World::new();
ecs.insert_resource(PlanarReflectionSettings {
    enabled: true,
    plane_point: [0.0, 0.0, 0.0], // a point on the floor
    plane_normal: [0.0, 1.0, 0.0], // points toward the reflective side
    plane_tolerance: 0.05,        // metres
    extra_planes: vec![PlanarReflectionPlane {
        plane_point: [-17.6, 1.5, -1.8],
        plane_normal: [0.0, 0.0, 1.0],
        plane_tolerance: 0.05,
    }],
    ..PlanarReflectionSettings::default()
});
```

When reflections are enabled, the renderer:

1. Mirrors the active camera across each active plane and writes each mirrored
   view and projection into its own camera uniform buffer.
2. Renders the sky and every opaque model from each mirrored camera into that
   plane's layer of `PlanarReflection`. The CPU instance cull set belongs to the
   main camera, so these passes draw all instances; otherwise off-screen
   reflected geometry would still be missing. Built-in PBR and billboard
   materials discard fragments behind the reflector plane through a per-plane
   world clip plane, so geometry behind the mirror cannot occlude the reflection
   even when the mirrored camera moves behind it.
3. The trace checks each active plane. Pixels whose world position is within
   that plane's `plane_tolerance` and whose normal faces the same way as the
   plane sample that plane's mirrored layer instead of marching.

Deferred lighting also receives all planes through the world bind group. Pixels
on a reflector use its exact plane normal for the IBL specular direction instead
of the octahedral G-buffer normal, whose quantization tilts `(0, 1, 0)` by a
fraction of a degree. Without that, the environment moon and stars are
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
Matte surfaces stay on their environment reflection because the roughness fade
weight is zero. Positional-light planar glare is rendered into a matching
half-resolution layer for every active plane while that plane's depth buffer is
current.

## Algorithm

`Crates/renderer/src/reflection_trace.wgsl` runs once per pixel:

1. Read depth and the G-buffer. The G-buffer emissive alpha stores the
   deferred camera distance (zero on the cleared sky); pixels overwritten by
   later forward opaque draws no longer match that distance and are skipped,
   along with the sky.
2. Rebuild the surface position, normal, and `PBRData`, then read the stored
   `EnvironmentSpecular` value for this pixel.
3. If planar reflections are active and the surface lies on a reflector plane
   with a matching normal, sample that plane's mirrored layer and emit the same
   `(delta, coverage)` result. Otherwise continue with the screen-space path.
4. March one mirror ray in world space. Step length starts at roughly 2 % of
   the starting view depth and grows by 1.06 per step, up to 64 steps.
5. Sample the front depth buffer and the back-face depth for each projected
   point and linearize both. When a back-face depth exists at the pixel, a ray
   counts as a hit while its view depth lies between the visible front depth
   and the back-face depth. That volume test reflects foreground objects on
   their far side (a close sphere beside a polished cube face, or a player
   capsule in a mirror sphere) without latching onto rays that merely pass
   behind a nearby silhouette. Pixels without a back-face sample use the
   bounded surface-thickness shell instead. A front-to-back crossing is
   bisected so a coarse step cannot miss it, and rays moving toward the camera
   may accept a foreground hit even when the previous sample was not in front
   of the visible surface. Far-plane samples are treated as sky and use the
   rendered skybox from scene color when the ray stays on screen, which keeps
   sky reflections at full resolution instead of the environment cube's mips.
6. Refine a hit with six bisection steps, then sample scene color bilinearly.
7. Fade the contribution at the maximum trace distance (sky hits skip it). The
   reflection ends at the real hit boundary; the screen edge is a hard limit, so
   there is no screen-fixed border mask.
8. If the ray never hits geometry or sky (it left the screen or pointed behind
   the camera), sample the camera-centered reflection probe along the surface
   reflection direction with explicit derivative-based mip filtering. The probe
   includes lit geometry, off-screen rooms, and transparent surfaces.
9. Output `(delta, SSR coverage)`. The probe fallback contributes to the delta
   but leaves alpha at zero so `DebugView::Reflections` still shows only
   screen-space hits.

`Crates/renderer/src/reflection_composite.wgsl` copies the full-resolution
scene color and adds the reflection delta 1:1.

## Debugging

- **Rendering panel**: "Screen-space reflections" and "Reflection intensity".
- **Pipeline panel**: stage tiles for reflection coverage, the signed
  reflection delta, the stored environment-specular term, and the planar
  reflection buffer. The scene-color tile is the post-composite HDR target.
- **Debug view**: `DebugView::Reflections` ("Reflection coverage") shows the
  alpha coverage channel, so it is obvious which pixels produced a screen-space
  hit; probe fallback pixels are not included in that alpha channel.
  `DebugView::ReflectionDelta` shows the signed change around mid-grey, and
  `DebugView::EnvironmentSpecular` shows the exact IBL term the trace replaces.
- **Timing**: the trace and composite are attributed to the `gpu reflections`
  stage in the Performance panel, the Pipeline panel, and the performance CSV.

## Known limits

- **Probe fallback**: geometry outside the view cannot be reflected by the
  screen-space trace. On-screen hits use the full-resolution scene; off-screen
  and behind-camera directions fall back to the camera-centered scene probe.
  The probe is one capture position, so it has no per-object parallax, uses a
  fixed 512² face resolution with mip filtering, and refreshes with the frame.
  The planar pass is still exact for surfaces on its plane. A flat mirror
  facing the camera mostly reflects the room behind the viewer, and a polished
  sphere reflects directions from behind the camera around to the room in
  front, so the probe supplies most of their reflection content.
- **Four planar planes**: `PlanarReflectionSettings` supports up to four
  reflector planes (the primary plane plus `extra_planes`). Use the
  screen-space trace for any other reflective surfaces.
- **Plane clipping**: built-in PBR and billboard materials discard fragments
  behind each reflector plane via the world clip plane. Custom forward shaders
  that do not read the `clip_plane` world binding may still render behind a
  plane; keep such geometry in front of the reflector or add the clip check.
  The reflector itself must be single-sided with its visible side facing the
  reflective side; otherwise the mirrored camera sees it and it occludes the
  reflection.
- **Back-face thickness**: the volume test covers closed opaque deferred
  geometry. Single-sided meshes (floor and wall planes, thin panels) and
  non-deferred or masked materials have no back-face depth and fall back to the
  fixed surface-thickness shell, so very thick foreground objects can still be
  clipped against those surfaces. The pass adds one depth-only draw of opaque
  deferred models and one full-resolution depth readback per frame when
  reflections are enabled.
- **Planar and probe cost**: each planar plane renders every model a second time
  at full render resolution into its own HDR layer and adds a half-resolution
  planar glare layer when light glare is on. The probe additionally renders six
  frustum-culled 512² faces plus its mip chain; a moving camera recaptures every
  frame, while a stationary camera refreshes at half or quarter rate depending
  on scene changes. Reflections remain opt-in for that reason and are disabled
  at startup on mobile in the example.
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
