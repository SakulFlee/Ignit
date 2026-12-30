# Render-stage debug views

Ignit can display individual render-stage buffers instead of the final image.
There are two ways to inspect them:

- **Pipeline panel** — a live tile grid of every stage, with per-stage GPU
  timings and channel blending. The grid reflows its columns with the panel
  width. Click a tile to inspect it fullscreen; click the selected tile again to
  turn the view off.
- **Fullscreen view** — the `Debug view` dropdown or a stage tile in the
  Pipeline panel. The chosen stage replaces the final scene image.

Both modes are display-only. They sample the buffers the renderer already
produced; they do not change shading, resolution, or the render graph apart
from the extra presentation pass.

## Stages

| Stage | Source |
|-------|--------|
| Scene color | HDR scene colour after reflections, transparency, and volumetrics, before TAA/tonemap |
| Depth | Scene depth, auto-ranged across the visible scene |
| G-buffer albedo | Deferred target 0 (albedo and ambient occlusion in alpha) |
| G-buffer normal | Deferred target 1, octahedral-decoded normal |
| G-buffer rough/metal | Deferred target 1: roughness in red, metallic in green |
| G-buffer emissive | Deferred target 2, HDR emissive |
| Light grid | Tiled light counts from the light-culling pass |
| Bloom | A bloom mip selected with the **Bloom mip** control |
| Light glare | Screen-space glare target |
| Volumetrics | One froxel slice from the volumetric grid |
| Reflection coverage | Screen-space reflection weight stored in alpha |
| Reflection delta | Signed change in the specular IBL term the trace replaces |
| Environment specular | The exact specular IBL term stored for the trace |
| Planar reflection | The primary mirrored offscreen pass (planar layer 0) |
| Shadow map | The selected 2D shadow layer, cropped to its rendered region |
| Point shadow map | The selected point-light cube face |
| TAA color | The current frame's resolved TAA output |
| TAA history | The previous frame's resolved TAA output, used for reprojection |
| SMAA edges | SMAA edge-detection mask |
| SMAA blend | SMAA blending weights |
| FXAA input | The LDR tonemapped image fed to FXAA |

Stages that depend on a disabled feature are hidden from the grid, and a
fullscreen view of a stage that becomes unavailable is cleared:

- G-buffer and light-grid stages need deferred rendering.
- Bloom and glare need bloom enabled; glare also needs light glare.
- Volumetrics need a `VolumetricSettings` resource with `enabled = true`.
- Reflection stages need deferred rendering and reflections enabled in the
  Rendering panel. The planar stage also needs an enabled
  `PlanarReflectionSettings` resource.
- Shadow stages need shadow layers or cube faces.
- TAA, SMAA, and FXAA stages need the matching anti-aliasing mode. FXAA has no
  intermediate buffer of its own, so the stage shows its LDR input.

The light-grid, reflection-coverage, and reflection-delta tiles are
visualisations, not raw readbacks: the light grid maps per-tile light counts to
a heat ramp, reflection coverage shows the alpha weight as luminance, and the
reflection delta is centred on mid-grey so removals are darker and additions
are brighter. The froxel view loads one slice of the 3D grid.

## Controls

Shadow comparison quality is changed from the Rendering panel's **PCF** control
(`ShadowSettings::pcf`), not from the Pipeline panel.

The Pipeline panel exposes these runtime settings:

- **Debug view** — the fullscreen stage, or `Off`. Only stages that are
  available this frame are listed.
- **Channels** — four checkboxes (`R`, `G`, `B`, `A`) for colour stages.
  Selected RGB channels keep their own colour and are blended together; alpha
  is added as luminance. Useful for isolating roughness/metallic from the
  packed G-buffer target, or the occlusion channel from albedo.
- **Exposure** — a `1 - exp(-colour * exposure)` curve applied to HDR stages
  before they reach the LDR tile or surface. `0` keeps raw clipped values.
- **Bloom mip** — picks a bloom level (mip 0 is half resolution). The slider is
  hidden and the note explains why when bloom is disabled.
- **Volume slice** — picks a froxel slice; the label shows the slice count
  resolved from the active volumetrics quality and max distance. The slider is
  hidden when volumetrics are disabled.
- **Layer** and **Point face** — separate dropdowns for the 2D shadow map array
  layer and the point-light cube face.

All of these live on `RenderSettings` (`debug_view`, `debug_channels`,
`debug_exposure`, `debug_bloom_mip`, `debug_volume_slice`,
`debug_shadow_layer`, `debug_point_face`) and can be changed from a system as
well as from the UI.

## Implementation notes

- `DebugView`, `DebugChannel`, and `DebugChannels` are defined in
  `ignit_renderer`.
- `DebugViewRenderer` owns a fixed 4 × 6 atlas of 256 × 144 tiles. The
  renderer records `ScenePass::DebugOverview` after the AA passes and draws
  each available stage into its tile with `set_viewport`.
- The atlas is published as `DebugViewAtlas` and registered with the UI
  renderer under the reserved `__ignit_debug_stage_atlas` texture name. Tiles
  are sampled with `UiImageStyle::uv` rectangles, so one texture serves the
  whole grid.
- The atlas is only rendered while the Pipeline panel is visible; closing the
  panel costs nothing.
- Each tile has its own parameter and depth-range buffers. Sharing them would
  make all tiles read the last written value, because `Queue::write_buffer`
  copies land before the command buffer executes.
- Depth tiles run the same coarse range-reduction compute pass as the
  fullscreen depth view, once per tile.
- GPU timings come from the existing stage timestamps. Bloom and glare have no
  dedicated timestamp slot, so their tiles show no time.

## Limitations

- There is no pixel-value readback or per-draw pipeline state. Inspecting a
  single draw still needs an external capture tool.
- The atlas tiles are a low-resolution visualisation; the fullscreen view
  samples the real stage buffer at render resolution.
- Shadow maps are square and letterboxed in the wider viewport; screen-space
  stages fill the viewport, using the scene's display aspect rather than the
  texture's pixel aspect.
