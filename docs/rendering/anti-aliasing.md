# Anti-aliasing

Ignit exposes anti-aliasing through `AppSettings::anti_aliasing` and the live
`RenderSettings` resource. The 3D scene post chain owns AA; 2D, UI, and text
render afterward and stay sharp.

| Mode | Kind | Where it runs | Cost | Best for |
|------|------|---------------|------|----------|
| `Off` | none | — | none | Debug views, low-end targets |
| `Fxaa` | spatial | LDR, after tonemap | low | Default; cheap edge smoothing |
| `Smaa` | spatial (SMAA 1x) | LDR, after tonemap | medium | Higher-quality static edges |
| `Taa` | temporal | HDR, before tonemap | medium–high | Thin geometry, subpixel detail, stable edges |

FXAA remains the default. SMAA is opt-in and keeps its `Low`/`Medium`/`High`/
`Ultra` quality presets through `AppSettings::smaa_quality` / `RenderSettings`.
TAA is opt-in.

## TAA

`Taa` renders the scene with a per-frame subpixel camera jitter (a Halton 2,3
sequence) and resolves the result in `Crates/renderer/src/taa.rs`. The resolve:

- reprojects the previous frame with the current depth buffer and the previous
  unjittered view-projection, so camera motion is handled exactly;
- keeps the previous depth buffer, reconstructs the previous world position at
  the reprojected pixel, and rejects history when it disagrees with the current
  world position, which removes disocclusions;
- clamps the history to the current 3×3 neighborhood, which suppresses ghosting
  from moving geometry and reprojection error along edges;
- keeps the current sample for the skybox (depth at the far plane) to avoid
  smearing the sky across camera rotations;
- blends 10 % current / 90 % history while the history is valid.

The resolve output doubles as the history texture, so it is written once and
then consumed by the tonemap pass instead of adding a separate resolve target.
History is invalidated on mode changes, resizes, surface-format changes, and
detected camera cuts (a large position or view-projection change). Renderer
owners can also call `Renderer::reset_temporal_history` explicitly.

### Known limits

TAA does not yet have a per-object velocity buffer. Moving geometry is handled
by depth rejection and the neighborhood clamp rather than by explicit motion
vectors, so fast-moving objects lose temporal accumulation and fall back to the
current sample. Transparent and alpha-masked surfaces are covered by the same
depth/clamp path: alpha-masked geometry writes depth and resolves normally,
while blended transparency does not write depth and therefore does not
accumulate history.

TSAA (multiple jittered scene samples per frame, averaged before resolve) is not
implemented. The camera-jitter, history, and reprojection foundation here is
what a TSAA variant would build on; its sample count and cost should be
evaluated before adding it.

### SMAA variants

SMAA 1x is implemented; its color/depth edge detection is the upstream WGSL
port. SMAA T2x would share the temporal foundation that TAA now provides but is
not implemented. SMAA S2x/4x need subsample-index or MSAA plumbing rather than
more search steps and are intentionally not pursued for now.
