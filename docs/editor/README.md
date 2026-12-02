# Ignit editor stack

The v1.8 editor work is split into a headless shell and document-specific
plugins.

| Crate/app | Responsibility |
|---|---|
| `ignit_editor` | Documents, selection, property descriptors, panel registry, project layout, snapshot undo/redo |
| `ignit_ui_editor` / `Examples/ui-editor` | WYSIWYG `.ui.ron` editing: outliner, canvas, inspector, themes, docking |
| `ignit_scene_editor` / `Examples/scene-editor` | Procedural scene editing: outliner, 3D viewport picking, transforms, shapes, materials, lights, camera, environment |
| `ignit_ui` docking | `UiDockLayout`, tabs, splitter drag, drag-to-dock, persisted layouts, `UiViewportRect` |

The scene editor uses the docked 3D viewport from `UiViewportRect` rather than
an offscreen render texture. The active camera aspect and renderer viewport are
updated by the engine runtime; this keeps AA, bloom, glare, volumetrics, and
resize behaviour on the normal render path.

## Scene document additions

`ignit_procgeo::scene` now carries optional stable entity IDs and first-class
`lights`, `camera`, and `environment` sections. Existing scene RON remains
valid because these fields are serde-defaulted.

## Current limitations

- The scene viewport does not yet use an offscreen UI texture widget.
- Picking selects entities by a transform/bounding-sphere approximation.
- The selection gizmo is a screen-space marker, not a draggable translation
  handle.
- The unified `Examples/editor` application is not implemented yet: the UI and
  scene editor modules each own their `EditorShell`/`UiDockState`, so hosting
  both currently requires a shared-shell refactor.
