# Ignit editor stack

The v1.8 editor work is split into a headless shell and document-specific
plugins.

| Crate/app | Responsibility |
|---|---|
| `ignit_editor` | Documents, selection, property descriptors, panel registry, project layout, snapshot undo/redo |
| `ignit_ui_editor` | WYSIWYG `.ui.ron` editing: outliner, canvas, inspector, themes, docking |
| `ignit_scene_editor` | Procedural scene editing: outliner, 3D viewport picking, transforms, shapes, materials, lights, camera, environment |
| `ignit_editor_app` / `Examples/editor` | Unified desktop editor: one shell, shared panels, document tabs, and a centre viewport that follows the active document type |
| `ignit_ui` docking | `UiDockLayout`, tabs, splitter drag, drag-to-dock, persisted layouts, `UiViewportRect` |

The scene editor uses the docked 3D viewport from `UiViewportRect`. The active
camera aspect and renderer viewport are updated by the engine runtime; this
keeps AA, bloom, glare, volumetrics, and resize behaviour on the normal render
path. The viewport tab can be closed, tabbed with panels, or floated: the
floating window renders the scene into an offscreen target that the UI samples,
while 3D debug overlays keep compositing into that target.

`ignit_editor_app` composes the document-specific crates into one application.
It opens both document types in one `EditorShell`, keeps a
shared outliner and inspector, and switches the centre view between the 3D
scene and the UI preview canvas. Undo/redo is scoped to the active document by
the shell.

`EditorAppSettings::toggle_key` turns the editor into an in-game overlay, like
the debug UI. The templates add it after `DebugUiModule` and start it hidden on
`F1`; `F2`–`F6` toggle the optional debug panel windows. Hiding the editor
restores the game's active camera, its authored aspect, the cursor grab state,
the adaptive render scale, and the full-window render viewport.

When the editor starts visible (the standalone `Examples/editor`), it reparents
the five debug panel windows into its own root and keeps them as optional dock
tabs. The debug panels keep the same state and systems, so the editor and the
standalone debug overlay share their content. The debug overlay's own top bar
and toggle are disabled when the editor owns the panels.

On Android and iOS the hidden editor installs a touch `Editor` button in the
top-right corner, so the overlay does not depend on a function key.

The top bar is a `UiMenuBar` with File, Edit, Scene, View, and Help menus.
`View` toggles the viewport, floats it, and opens the optional Outliner,
Inspector, and debug panel windows; F2-F6 remain shortcuts for the debug panels.
`Help` opens in-editor Shortcuts and About dialogs. The menu model and submenu
handling live in `ignit_ui::menu`, so other apps can reuse them. Submenus expand
on hover, while top-level menus switch only when clicked.

Scene/UI load failures, save failures, and save-all failures also post a
`UiNotifications` card and write to the Console log, so a broken asset path is
visible without opening a separate diagnostics panel.

## Scene document additions

`ignit_procgeo::scene` now carries optional stable entity IDs and first-class
`lights`, `camera`, and `environment` sections. Existing scene RON remains
valid because these fields are serde-defaulted.

## Current limitations

- The floating viewport body is rectangular; the scene image is not masked to
  the window's rounded corners. 2D and owned-submission overlays stay on the
  surface rather than inside the offscreen scene texture.
- Picking selects entities with a rotated/scaled ray-AABB test against their
  shape extents, not the rendered triangles.
- The selection gizmo is a screen-space marker, not a draggable translation
  handle.
- The unified editor does not yet implement file open dialogs; it opens the
  scene and UI paths supplied in `EditorAppSettings`.
- The scene camera is left-drag pan + right-drag orbit + `F` focus-selection.
  A continuous WASD freecam is not implemented.

