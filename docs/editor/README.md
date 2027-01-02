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

The standalone launcher is `ignit-launcher`, available as a crates.io package
(`cargo install ignit-launcher`) and as a `ignit-launcher-<version>-<target>`
GitLab release binary. It opens projects in editor mode and installs a matching
`ignit` CLI into its local cache if one is not found. The unified editor is also
available as an in-game overlay in templates, where it starts hidden and toggles
with `F1`; `F2`–`F7` toggle optional debug panel windows.

```shell
cargo install ignit-launcher
ignit-launcher
```

The developer example remains available from the repository:

```shell
cargo run -p ignit_editor_demo
```

The editor opens unified scene documents in RON, JSON, TOML, or YAML that can
describe a 3D scene, a 2D scene, or a UI scene (`kind: Scene3D`, `Scene2D`, or
`Ui`), plus legacy `.ui.*` UI files and legacy `SceneBuilder` scenes.
`EditorAppSettings::initial_document` opens one document at startup (or none
for an empty workspace); further documents open from Project Explorer into
additional centre-viewport tabs, reusing an existing tab when the same path is
already open. The file content selects the editor mode, so a unified UI scene
saved with any extension opens in the UI editor and a unified 2D scene opens in
the 2D viewport. Every tab in the centre viewport shows its title, dirty
marker, and close button, and the active tab owns the outliner, inspector,
viewport, undo/redo, and per-tab view state (3D camera orbit/fly, 2D camera
pan/zoom, UI zoom/pan, outliner expansion, and selection).
Inactive tabs keep their document and history but tear down their previews
until activated again. Closing a dirty tab (or exiting with dirty documents)
opens a modal Save/Discard/Cancel prompt; cancelling or pressing `Esc` leaves
the document untouched, and failed saves keep the prompt open. Global menus
live in the editor top bar, Save/Close for scene documents live in the Scene
window, and Exit lives in the File menu. Mode-specific chrome stays scoped to
the active tab. UI documents keep the docked inspector, while scene documents
edit the selected object in a persistent bottom-left viewport **Object
Settings** panel.

## What it does

- **UI editing** — outliner, preview canvas with an accent selection outline
  and bottom-right resize grip cursor, inspector with swatch-driven HSV
  color-wheel picking (RGB/HSV/HSL/HEX modes, sliders, numeric fields, alpha,
  and hex), theme editor, and docking, using `spawn_document` so the preview
  materializes documents the same way a running game does.
- **Scene editing** — outliner with expandable object rows that show their
  attached ECS components, modifier-assisted multi-selection (Shift-click range
  and Ctrl/Cmd-click toggle in the outliner, Shift/Ctrl picking in the
  viewport) with multi-row highlighting, accent mesh-silhouette selection
  outlines around selected models and objects, transforms and duplicate/delete
  applied across the compatible selection, bottom-left Object Settings with
  grouped Position/Rotation/Scale rows and Euler XYZ rotation degrees, separate floating
  Add Shape and Import Model dialogs, and picking in a docked or floating 3D
  viewport. Always-on viewport markers indicate live lights, physics and audio
  trigger volumes, and positional audio sources without enabling debug
  visualization. The viewport toolbar adds an atom-icon physics preview toggle
  beside the transform and orientation controls; it pauses and resumes live
  3D host physics while the editor is open, or runs an isolated preview of the
  active scene's physics declarations when no host physics bodies exist. The
  viewport uses the normal render path, so AA, bloom, volumetrics, and resize
  behaviour match the game.
- **2D editing** — unified 2D scene tabs preview shapes with the existing 2D
  renderer through the editor-managed viewport, with multi-selection, full
  property/collider/pivot/clip/background editing, groups, an Add 2D Shape dialog,
  camera/physics/group creation from both the Scene window and the Add 2D Shape dialog, Move/Rotate/Scale gizmo handles, direct drags, modal
  `G`/`R`/`S` transforms, snapping, `F` framing, `P` isolation, and live
  Editor/Scene camera preview (orthographic and perspective). Authored collider
  markers are always shown; an optional `physics2d` preview provides isolated
  simulation through the viewport physics preview icon or Scene → 2D Physics Preview
  Play/Pause/Reset/Step controls without mutating the document. The Add 2D/3D
  Shape dialogs open inside the active viewport above Object Settings (or beside
  it when the dialog is taller than the remaining space) instead of behind the
  Scene panel. The 2D orientation toolbar shows only World/Local, and the scene
  camera marker is drawn only when the camera is selected in the editor camera
  view.
- **Hierarchy and context actions** — right-clicking a Scene outliner row or
  empty area opens a context menu with Add Shape, Add Group, Group Selection /
  Group Together, Ungroup, Move to Root, Move into `<group>` entries for every
  valid parent group, Duplicate, and Delete. The same grouping and parent
  actions work in 2D and 3D. Adding a shape while a group is selected parents it
  into that group, and adding another while its child is selected keeps the same
  parent group so repeated adds stay in the group. Grouping wraps the selection
  in a new group while preserving world transforms; moving between groups and
  ungrouping also preserve world transforms.
- **Scene layers** — a 3D or 2D scene can reference other scene documents as
  ordered `layers`. Dragging a UI scene from Project Explorer onto the active
  scene viewport adds a layer; its outliner row exposes label, path, visibility,
  and ID properties plus duplicate/reorder/delete commands. Visible UI layers
  are resolved and spawned with namespaced node IDs, fitted into the active
  viewport above the 3D/2D scene and below editor panels; matching-kind 3D
  layers are composited read-only with scoped IDs, with nested picks mapping to
  the owning layer row and double-click opening the child scene. A 2D layer
  nested under a 3D scene is composed into a separate 2D overlay and rendered in
  a bottom-right corner inset with its own camera, background, and physics
  settings; a 3D layer under a 2D scene is rejected. Scene → Reload Layers
  re-resolves layer changes; hiding, removing, or switching tabs tears preview
  roots down. The same resolver/composer and UI-layer helpers are available to
  runtime games.
- **Project Explorer** — bottom-docked split browser with double-click/Open
  for scene and UI documents, with a collapsible,
  indented folder hierarchy tree and direct-child asset-card grid (texture image
  previews plus PBR-shaded geometry-rendered glTF model thumbnails that play
  their first animation clip on hover, and audio cards with a Play/Stop preview
  toggle that loops through the `Ui` mixer bus), a single toolbar with Refresh
  and clickable chevron path breadcrumbs aligned to the grid column, inline `×`
  search clear, footer asset count (plus the active audio preview), catalog-
  backed search across the whole project, and a desktop-gated right-click
  context menu for New Folder/Rename/Delete/Cut/Copy/Paste file operations
  (plus Open for scene and UI documents). Backed by the
  platform-agnostic asset catalog (including manifest-backed logical paths for
  web), with metadata/mtime invalidation and drag-and-drop import of glTF
  models and textures onto material slots or previews, plus UI scenes onto the
  scene viewport to add layers. Clicking an audio card selects it and starts
  previewing; clicking it again stops it, selecting another audio card replaces
  it, and previews stop when the editor hides or the card leaves the current
  explorer view. The active preview card shows a small waveform strip once
  analysis is ready, and the F10 Audio panel shows the detailed waveform and
  spectrogram for the previewed clip or selected audio source. Object Settings
  exposes a compact `×` deselect button; `D` and `Esc` also clear selection and
  stop an active audio preview.
- **Docking and layout** — the scene viewport and panels are ordinary dock
  items; layouts persist in the document's format of choice.
- **Overlay mode** — when the editor is an in-game overlay, hiding it restores
  the game's camera, aspect, cursor grab, adaptive render scale, and full-window
  viewport; if the active document is a 2D scene, that scene is shown in-game
  immediately. On Android and iOS a touch button toggles it where no function
  key exists.
- **Menus and shortcuts** — File, Edit, Scene, View, and Help menus in the
  editor top bar; viewport float/close/reopen; camera orbit and
  free-flight controls; mode-specific 3D viewport toolbars/Object Settings and
  UI canvas/Inspector chrome.

## Deep dive

[Editor architecture](architecture.md) covers the crate split, viewport and
offscreen rendering, document formats, menu and dock behaviour, scene document
fields, camera controls, quick settings, and current limitations.
