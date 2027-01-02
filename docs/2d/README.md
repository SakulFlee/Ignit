# 2D overview

Ignit renders 2D worlds with their own camera, batching renderer, and physics
backend. The 2D path is separate from the 3D descriptor pipeline: shapes and
text are extracted from the ECS and drawn by `Renderer2D` in screen space, then
composited with UI and text overlays.

## The pieces

- **`ignit::twod` (`ignit_2d`)** — `Camera2D`, `Transform2D`, `Shape2D`,
  `ColliderShape`, clipping, and quad batching. `Vertex2D` is shared with 2D
  text and billboards.
- **`ignit_2d::document` (`Scene2D`)** — serializable 2D scene model
  (`Scene2DShape`, `Scene2DTransform`, `Scene2DCamera`, `Scene2DPhysics`)
  matching `ShapeGeometry` semantics, with conversions to the runtime camera,
  geometry, and transform types.
- **`ignit_scene_document`** — unified 3D/2D/UI scene envelope with ordered
  layer references, asset-root resolution/validation, and the
  `Scene2DEditorDocument` editor document.
- **`ignit::renderer::Renderer2D`** — draws the extracted 2D shapes and text.
- **`Scene2DModule`** — installs the 2D runtime pieces.
- **`ignit_physics_2d`** — optional Rapier 2D backend with `PhysicsModule2D`.
- **`ignit_text`** — SDF glyph atlases and text meshes for 2D and billboards.
- **`ignit_billboard`** — camera-facing labels realized as normal models.

## Coordinates

World-2D uses **metres** and **+Y up**, matching the 3D world and physics. UI
and screen space remain **+Y down** in pixels. Do not flip axes by hand:
`Camera2D::world_to_screen` and `screen_to_world` convert between them, and
`UpdateCursorWorld2DSystem` converts the cursor for physics and gameplay. See
[World-anchored UI](world-anchored-ui.md) for the current projection helpers and
the deferred general anchor API.

## Scene documents

`Scene2D` stores shapes (`Rect`, `Triangle`, `Circle`, `Polygon`), size,
pivot, transform, color, z order, visibility, optional clip rectangle, optional
groups and parent relationships, an optional camera, optional physics
declarations (`Static`, `Dynamic`, or `Kinematic` bodies with automatic or
explicit colliders), and an optional linear background color. It round-trips
through `ignit_scene_document::SceneDocument` in RON, JSON, TOML, or YAML and
supports matching-kind 2D layers and UI overlays referenced by asset-root
logical path, plus a 2D layer nested under a 3D scene. `compose_resolved_scene`
flattens nested layers with scoped IDs and a source map; a nested 2D layer
under a 3D root becomes `ComposedScene::scene_2d`, and `Scene2DViewport` draws
it as a normalized corner inset while the 3D scene keeps the full viewport.
`ignit_ecs_bridge::scene_2d` converts document shapes and cameras to and from
`Shape2D` and `Camera2DComponent`; `ignit_physics_2d::scene_2d` converts
physics declarations to `RigidBody2D`, `Collider2D`, and `PhysicsModule2D`
settings. `Scene2DEditorDocument` implements `EditorDocument` for headless 2D
scene editing with multi-selection, groups, full property coverage, undo
snapshots, and structural commands.

## Physics

See [Physics overview](../physics/index.html) and [2D physics](../physics/2d.md)
for bodies, colliders, characters, queries, and events. The all-in-one
example's `Assets/Scenes/physics_2d.ron` is a loadable 2D physics scene for the
editor and preview and is nested into the all-in-one 3D gallery as the
`physics_2d` layer. In-game, the 3D gallery shows the nested 2D scene in a
bottom-right corner inset; `Tab` expands it to fullscreen and returns to the
corner preview. Hide the editor while a 2D scene is active to play that scene
in-game directly.
`minimal-2d` is the minimal static shapes example, authored in
`Assets/Scenes/minimal_2d.ron` and loaded through the unified scene document
resolver. Press `F1` to open the same scene in the editor.
Colliders can be derived from `Shape2D`, so the visual shape and physical shape
cannot drift.

## Text and labels

`ignit_text` builds glyph meshes using the shared `Vertex2D` layout, so world
text uses the same renderer and shaders as shapes. Billboards reuse that text
path for camera-facing labels. Changing the vertex format is a cross-crate
change; see [Vertex layout](vertex-layout.md) before touching it.

## Debug overlays

`PhysicsDebug2D` draws colliders, contacts, sensors, and body axes through
`Renderer2D`. Its settings live in Quick Settings and the debug UI Rendering
panel. It is an ordinary module you register only when needed.
