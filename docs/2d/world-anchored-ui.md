# World-anchored UI

**Decision for v1.8: deferred.**

World-anchored UI (health bars, labels, and markers that follow a 2D or 3D world
position) is not part of v1.8. The UI stack remains screen-space and is composed
after the scene. This keeps the v1.8 UI work focused on the retained UI,
docking, and text flow that already shipped.

## Why defer

- The 2D path can already express a screen position: `Camera2D::world_to_screen`
  converts a world point into the Y-down pixel space the UI uses.
- The 3D path needs the realized camera matrices, viewport inset, and
  depth-aware occlusion before a general anchor is useful. Those depend on the
  camera realization work rather than on physics.
- A partial anchor API would invite gameplay code to duplicate projection math
  with slightly different viewport and Y-flip rules.

## Current building blocks

- `ignit_2d::Camera2D::world_to_screen` — world point to screen pixels.
- `ignit_2d::ClipRect::from_camera` and `to_scissor` — world rectangle to a
  surface-space scissor rectangle; the same conversion an anchor needs.
- UI nodes are positioned in screen pixels, so an anchor only has to write the
  projected top-left position each frame.

## Follow-up

Issue #1512 tracks the implementation decision for the release after v1.8. If it
is picked up, the bridge should:

1. Live in `ignit_ui` and read the active camera resource.
2. Accept a world position and a pixel offset.
3. Clamp to the UI viewport, including the dock inset.
4. Be covered by a camera-move test in both 2D and 3D.

Until then, games that need a marker can call `world_to_screen` themselves and
write the result into a screen-space UI node.
