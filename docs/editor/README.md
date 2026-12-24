# Editor overview

Ignit's editor is a set of crates rather than one monolith: a headless shell
for documents, selection, properties, panels, and undo; a WYSIWYG editor for UI
documents; a procedural scene editor; and one application that combines both
into a shared workspace. It is built on the same ECS-native UI stack as games.

| Crate / app | Responsibility |
|-------------|----------------|
| `ignit_editor` | Documents, selection, property descriptors, panel registry, project layout, snapshot undo/redo |
| `ignit_ui_editor` | WYSIWYG `.ui.*` editing: outliner, canvas, inspector, themes, docking |
| `ignit_scene_editor` | Procedural scene editing: outliner, 3D viewport picking, transforms, shapes, materials, lights, camera, environment |
| `ignit_scene_document` | Unified versioned scene envelope for 3D, 2D, and UI scenes, layer resolution, and the 2D scene editor document |
| `ignit_editor_app` / `Examples/editor` | Unified desktop editor: one shell, shared panels, document tabs, and a centre viewport that follows the active document |
| `ignit_ui` docking | `UiDockLayout`, tabs, splitter drag, drag-to-dock, persisted layouts, `UiViewportRect` |

## Trying it

The unified editor is the standalone `Examples/editor` app and is also available
as an in-game overlay in the templates. In the templates the editor starts
hidden and toggles with `F1`; `F2`–`F7` toggle the optional debug panel windows.
The standalone example starts visible.

```shell
cargo run -p ignit_editor_demo
```

The editor opens UI documents (`.ui.ron`, `.ui.json`, `.ui.toml`, `.ui.yaml`)
and procedural scenes. `EditorAppSettings::initial_document` opens one document
at startup (or none for an empty workspace); further scene and UI documents
open from Project Explorer into additional centre-viewport tabs, reusing an
existing tab when the same path is already open. Mode detection is
extension-based and structured for a future 2D scene document type. Every tab
in the centre viewport shows its title, dirty marker, and close button, and the
active tab owns the outliner, inspector, viewport, undo/redo, and per-tab view
state (camera orbit/fly, UI zoom/pan, outliner expansion, and selection).
Inactive tabs keep their document and history but tear down their previews
until activated again. Closing a dirty tab (or exiting with dirty documents)
opens a modal Save/Discard/Cancel prompt; cancelling or pressing `Esc` leaves
the document untouched, and failed saves keep the prompt open. Global menus
and Save/Close/Exit controls live in the Project Explorer header instead of a
global top bar, so mode-specific chrome stays scoped to the active tab. UI
documents keep the docked inspector, while scene documents edit the selected
object in a persistent bottom-left viewport **Object Settings** panel.

## What it does

- **UI editing** — outliner, preview canvas with an accent selection outline
  and bottom-right resize grip cursor, inspector with swatch-driven HSV
  color-wheel picking (RGB/HSV/HSL/HEX modes, sliders, numeric fields, alpha,
  and hex), theme editor, and docking, using `spawn_document` so the preview
  materializes documents the same way a running game does.
- **Scene editing** — outliner with expandable object rows that show their
  attached ECS components, bottom-left Object Settings with grouped
  Position/Rotation/Scale rows and Euler XYZ rotation degrees, separate floating
  Add Shape and Import Model dialogs, and picking in a docked or floating 3D
  viewport. Always-on viewport markers indicate live lights, physics and audio
  trigger volumes, and positional audio sources without enabling debug
  visualization. The
  viewport uses the normal render path, so AA, bloom, volumetrics, and resize
  behaviour match the game.
- **Project Explorer** — bottom-docked split browser with double-click/Open
  for scene and UI documents, global File/Edit/Scene/View/Help menus and
  compact Save/Close/Exit controls, with a collapsible,
  indented folder hierarchy tree and direct-child asset-card grid (texture image
  previews plus PBR-shaded geometry-rendered glTF model thumbnails that play
  their first animation clip on hover), a single toolbar with Refresh and
  clickable chevron path breadcrumbs aligned to the grid column, inline `×`
  search clear, footer asset count, catalog-backed search across the whole
  project, and a desktop-gated right-click context menu for
  New Folder/Rename/Delete/Cut/Copy/Paste file operations (plus Open for
  scene and UI documents). Backed by the
  platform-agnostic asset catalog (including manifest-backed logical paths for
  web), with metadata/mtime invalidation and drag-and-drop import of glTF
  models and textures onto material slots or previews. Object Settings exposes
  a compact `×` deselect button; `D` and `Esc` also clear selection.
- **Docking and layout** — the scene viewport and panels are ordinary dock
  items; layouts persist in the document's format of choice.
- **Overlay mode** — when the editor is an in-game overlay, hiding it restores
  the game's camera, aspect, cursor grab, adaptive render scale, and full-window
  viewport. On Android and iOS a touch button toggles it where no function key
  exists.
- **Menus and shortcuts** — File, Edit, Scene, View, and Help menus in the
  Project Explorer header; viewport float/close/reopen; camera orbit and
  free-flight controls; mode-specific 3D viewport toolbars/Object Settings and
  UI canvas/Inspector chrome.

## Deep dive

[Editor architecture](architecture.md) covers the crate split, viewport and
offscreen rendering, document formats, menu and dock behaviour, scene document
fields, camera controls, quick settings, and current limitations.
