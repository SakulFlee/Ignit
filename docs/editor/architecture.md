# Ignit editor stack

The v1.8 editor work is split into a headless shell and document-specific
plugins.

| Crate/app | Responsibility |
|---|---|
| `ignit_editor` | Documents, selection, property descriptors, panel registry, project layout, snapshot undo/redo |
| `ignit_ui_editor` | WYSIWYG `.ui.*` editing: outliner, canvas, inspector, themes, docking |
| `ignit_scene_editor` | Procedural scene editing: outliner, 3D viewport picking, transforms, shapes, materials, lights, camera, environment |
| `ignit_scene_document` | Unified 3D/2D/UI scene envelope, ordered layer references and resolver, 2D scene model editor document |
| `ignit_2d::document` | Serializable 2D scene, shape, camera, transform, and physics declarations matching `ShapeGeometry` |
| `ignit_editor_app` / `Examples/editor` | Unified desktop editor: one shell, shared panels, document tabs, and a centre viewport that follows the active document type |
| `ignit-launcher` | Standalone project launcher binary (`cargo install ignit-launcher` or a release asset) |
| `ignit_ui` docking | `UiDockLayout`, tabs, splitter drag, drag-to-dock, persisted layouts, `UiViewportRect` |

The scene editor uses the docked 3D viewport from `UiViewportRect`. The active
camera aspect and renderer viewport are updated by the engine runtime; this
keeps AA, bloom, glare, volumetrics, and resize behaviour on the normal render
path. The viewport tab can be closed, tabbed with panels, or floated: the
floating window renders the scene into an offscreen target that the UI samples,
while 3D debug overlays keep compositing into that target.

UI documents and scenes can be RON, JSON, TOML, or YAML. The editor detects the
format from the file extension and saves in that same format; new documents and
unknown extensions default to RON. The project file, dock layout, and theme
paths follow the same rule. Opaque `dock_layout` and `editor_state` strings
inside a project keep their own encoding.

`ignit_editor_app` composes the document-specific crates into one application.
`EditorAppSettings::initial_document` opens at most one document at startup;
`None` starts with an empty workspace. The loader parses every file through the
unified `SceneDocument` envelope (with legacy 3D/UI fallbacks) and selects an
editor document from the parsed kind: `Scene3D` uses `SceneEditorDocument`,
`Scene2D` uses `Scene2DEditorDocument`, and `Ui` uses `UiEditorDocument`, so
the content kind wins over the file extension. Documents share one
`EditorShell` and open as multiple tabs in the centre viewport. Each tab
carries a title, dirty marker, and close button; the active tab selects whether
the centre shows the 3D scene viewport, the 2D scene viewport, or the UI preview
canvas. Undo/redo is scoped to the active document by the shell. Per-document
view state (3D camera orbit/free-flight, 2D pan/zoom, UI preview zoom/pan,
outliner expansion, and selection) is stored per `DocumentId`. Inactive tabs
keep their document and history but tear down preview entities and UI roots;
activating a tab resynchronizes them from the saved view state. Mode-specific
chrome follows the active tab: 3D scene tabs show the viewport transform
toolbars and Object Settings, 2D tabs show Object Settings without the 3D
toolbars, and UI tabs show the canvas and docked Inspector. The Scene window lists the active scene outliner
with a search filter, and scene properties are edited in a persistent
bottom-left **Object Settings** viewport overlay instead of the right-hand
Inspector column; UI documents keep the docked Inspector column beside the
preview canvas. The active UI preview canvas draws an accent selection outline
around the selected preview node and shows the resize cursor over its
bottom-right grip, matching the standalone UI editor. The editor also adopts
the standalone debug ECS panel alongside
the document panels: the ECS panel lists every attached ECS component and field
preview for checking realization, animation, and runtime state directly.

`EditorAppSettings::toggle_key` turns the editor into an in-game overlay, like
the debug UI. The templates add it after `DebugUiModule` and start it hidden on
`F1`; `F2`–`F7` and `F10` toggle the optional debug panel windows (Performance,
Console, Rendering, Animation, ECS, Pipeline, and Audio). Hiding the editor
restores the game's active camera, its authored aspect, the cursor grab state,
the adaptive render scale, and the full-window render viewport. Setting
`IGNIT_EDITOR=1` (for example through `ignit run --editor`) starts the editor
visible even when its settings start it hidden, and selects the standalone
layout-file slot.

## Project launcher

`ignit_editor_app::EditorLauncherModule` is the project launcher UI shown by
the standalone `ignit-launcher` binary and the `Examples/editor` app. Its
layout, labels, form fields, dialogs, and buttons are
authored in `Crates/editor_app/src/launcher_ui.ron` and spawned through the
normal retained UI document path; the Rust module only binds stable UI IDs to
filesystem and process work. The default view is the project list with pin and
remove actions, a search field, and a top-right **+ New Project** button. The
**New Project** dialog is a `UiWidgetSpec::Modal` overlay with name, parent
folder (defaulting to `~/Ignit`, with a native folder picker and a preview of
the resulting project folder), template dropdown, and an Initialize Git
checkbox. **Add Project** opens the native folder picker directly and registers
the selected project folder in the list. Projects are stored in
`<config dir>/Ignit/editor_projects.ron` with pinned entries sorted above
unpinned entries and then by most recent use.

Project folders must contain `Ignit.toml` and `Cargo.toml`. The launcher
resolves the `ignit` CLI from `IGNIT_CLI`, a version-matched cached local
install (`<cache>/Ignit/bin`), then the newest executable among sibling
binaries and `PATH` entries. If none exists it downloads the matching
`ignit-cli-<version>-<target>` GitLab release asset into that cache and verifies
its `SHA256SUMS` entry when present. Opening a project
spawns `ignit run` in the project root with `IGNIT_EDITOR=1` in the
environment and redirects its output to a cache log file. The launcher shows a
modal build log (a read-only, selectable/copyable multiline text box that follows
the tail automatically, with a progress bar and failure colouring) while cargo
runs, waits briefly after the app binary starts and closes the launcher if it
stays running, and keeps the log modal open with the failure status when the
build or startup exits unsuccessfully. Creating a project runs `ignit init --yes`
in the background, points development builds at the engine checkout that built
the launcher, and then opens it through the same build/launch flow. `IGNIT_EDITOR=1`
(or `ignit run --editor`) starts `EditorAppModule` visible even when its
settings normally start the editor hidden (`start_visible: false`); `F1`
continues to toggle it afterwards. Opened projects are still ordinary project
apps: the launcher does not load their UI or scene documents into its own
process.

The default workspace docks the Scene window on the left, the 3D viewport in
the centre, and the full-width **Project Explorer** along the bottom;
`View → Project Explorer` focuses or reopens it. Project Explorer is backed by the platform-agnostic
`ignit_file_manager::AssetCatalog` via `FileManager::asset_catalog()`, so
desktop, Android, iOS, and future manifest-backed web sources share one
logical runtime view. Scanned backends build the catalog recursively from the
runtime `Assets/` tree; manifest-backed backends supply the same logical paths
with optional URLs, sizes, content hashes, and type metadata. Logical paths
(forward-slash, relative to `Assets/`, no `Assets/` prefix) are kept separate
from storage URLs and are the only paths stored in scene references, texture
slots, saves, and drag payloads. Catalog validation rejects unsafe paths,
duplicates, and case-only collisions, and authoring-only `Assets/Sources/` is
excluded, matching Android's `ignitStageAssets` exclusion and iOS's
`rsync --exclude 'Sources'`. The cached index is refreshed manually with
**Refresh** or automatically when catalog paths or available metadata/mtimes
change; the two-second poll keeps the previous entries between checks, and
backends that report no mtimes still refresh from catalog changes.
`AssetCatalogCapabilities` gates future asset mutations and keeps static web
targets read-only. Arbitrary runtime folders such as
`Props/Robots/Drone.glb` or `Art/Env/Sky/cliff.dds` are indexed recursively
and copied by the packaging steps without conversion.

When the editor starts visible (the standalone `Examples/editor`), it reparents
the seven debug panel windows into its own root and keeps them as optional dock
tabs. The debug panels keep the same state and systems, so the editor and the
standalone debug overlay share their content. The debug overlay's own top bar
and toggle are disabled when the editor owns the panels.

On Android and iOS the hidden editor installs a touch `Editor` button in the
top-right corner, so the overlay does not depend on a function key.

The document tabs live inside the centre viewport strip and act as the
document switcher. A dedicated top bar reserves a 44 px strip across the top of
the editor; its `UiMenuBar` with File, Edit, Scene, View, and Help menus is
left-aligned, while the status line sits on the right so editor-wide actions
remain directly reachable in fullscreen mode and disappear with the overlay
outside editor scope. Save and Close for scene documents live in the Scene
window; Exit lives in the File menu. Project Explorer keeps its own search,
Refresh/breadcrumb toolbar, picker bar, and asset status; none of the global
editor menus or action buttons live there. Search fields show a muted
placeholder until focused or typed into. Closing a dirty tab, using File →
Close Active, or requesting application exit (close button, window close
request, or File → Exit) opens a modal unsaved-changes dialog with
Save/Discard/Cancel actions. A multi-document
exit uses one aggregate Save All / Discard All / Cancel prompt; a failed save
keeps the dialog and document open, and Cancel or `Esc` preserves state.
Opening the prompt releases a grabbed cursor, and button captions update both
the child label node and the widget label so they never draw twice. The
active viewport has centered sticky panels separated by visible gaps: a
Move/Rotate/Scale icon box, a separate World/Local/View orientation box
(`⊕`/`❖`/`○`), and a generated atom-icon physics-preview toggle, plus a
transform shortcut HUD overlay; these stay inside the docked or floating
viewport rectangle. Hovering any of those buttons shows a tooltip with its
action and shortcut; orientation shortcuts are `4` (World), `5` (Local), and
`6` (View). `View` toggles the viewport, floats it, opens the dockable Model
Preview, and opens the optional Outliner, Inspector, and debug panel windows;
F2–F7 and F10 remain shortcuts for the debug panels, with ECS on F6. The Scene
window has a search field with an inline `×` clear control above Add/Import
Model/Preview and scrolls its full row list (including models trailing after procedural
entities). Scene object rows with realized preview entities have a `▸`/`▾`
disclosure arrow; expanding one lists the short names of the ECS components
attached to its preview or adopted entities (including model, skin, animation,
light, and host-world components). Clicking a component row selects its owning
scene object, collapsing hides the children again, and searching also matches
attached component names. Normal clicks replace the selection with one item;
Shift-click selects the visible row range from the last plain anchor (or adds
the clicked row when the anchor is not visible), and Ctrl/Cmd-click toggles a
row in or out of the selection. Every selected scene row is highlighted while
component rows remain owned by their object, and selecting a single scene
entity auto-expands its component rows; manually collapsing it keeps it
collapsed while the selection is unchanged. The standalone scene editor uses
the same expandable outliner rows.
Window title/tab-strip clearance is handled globally by the layout engine:
floating-window content automatically starts below the title bar unless the
window is in a docked tab group, where the dock strip already owns that space.
The default Scene dock column is 32% wide so the outliner and viewport share
the top row comfortably.
`Help` opens in-editor Shortcuts and About dialogs. The menu model and submenu
handling live in `ignit_ui::menu`, so other apps can reuse them. Submenus expand
on hover, while top-level menus switch only when clicked.

The Add 2D/3D Shape dialogs open in the active viewport above Object Settings,
or beside it when a tall dialog cannot fit above the panel, so they no longer
sit behind the Scene window or clip against the root edge.

The viewport **Object Settings** panel stays anchored bottom-left inside the
active scene viewport while an object is selected and hides completely when the
selection is cleared. It lists the primary selected object's grouped
properties; when multiple scene objects are selected the header shows the
selection count and the primary being edited. Transform edits (Position,
Rotation, and Scale) apply to every compatible selected entity and model, while
identity, shape, and material edits apply to the primary object. Transform
vectors render as
labeled inline **Position**, **Rotation**, and **Scale** rows with X/Y/Z fields;
rotation is edited in Euler X/Y/Z degrees and converted to the stored
quaternion. The panel widens enough for full transform rows and expands to its
actual content height; it only clamps and scrolls when the content would
exceed the viewport. Its header has an `×` deselect button in the upper-right
corner. Metallic and roughness properties are bounded to `0.0..=1.0` both in
their editor metadata and on typed input. The panel follows the viewport when
it is docked or floating. UI documents hide this overlay and use the docked
Inspector column instead.

Scene/UI load failures, save failures, and save-all failures also post a
`UiNotifications` card and write to the Console log, so a broken asset path is
visible without opening a separate diagnostics panel.

## Scene document additions

`ignit_procgeo::scene` now carries optional stable entity IDs and first-class
`lights`, `audio_sources`, `audio_zones`, `camera`, `environment`, and `models`
sections. Existing scene RON remains valid because these fields are
serde-defaulted. Per-entity physics also covers body density, gravity scale,
linear/angular damping, collision masks, and contact-force thresholds in
addition to motion, collider shape, sensors, friction, and restitution.

The `models` section imports glTF assets from the asset root managed by
`FileManager` (`Assets/Models/...`). The transform is composed under the
asset's own node hierarchy, so authored node offsets and rotations are kept:

```ron
models: [
    Model(
        label: Some("Helmet"),
        path: "Models/DamagedHelmet.glb",
        transform: Transform(
            position: (10.0, 2.2, 0.0),
            rotation: (1.0, 0.0, 0.0, 0.0),
            scale: (1.0, 1.0, 1.0),
        ),
    ),
]
```

Entries that reference the same path share one import and become multiple
instances. The scene editor previews, lists, picks, and edits model placements.

A model can carry non-destructive `import_adjustments` composed between the
scene placement and the asset's node hierarchy:

```ron
import_adjustments: Transform(
    position: (0.0, 1.0, 0.0),
    rotation: (1.0, 0.0, 0.0, 0.0),
    scale: (0.5, 0.5, 0.5),
),
```

The effective placement is `transform * import_adjustments`: import
adjustments translate, rotate, and scale the imported asset in its local space
without changing the scene placement transform, so moving or resetting the
model in the scene leaves its import corrections intact. The field defaults to
identity and is omitted when identity, so existing scenes parse and round-trip
unchanged.

A model can also carry `material_overrides`, keyed by imported part and
material slot. Each override is a sparse per-channel PBR patch (base colour,
metallic, roughness, normal, occlusion, emissive, and alpha) whose omitted
channels stay inherited from the imported glTF material. Untouched imported
textures, factors, and material properties are preserved. Overrides are part of
the scene document format, so they are saved with the scene in RON, JSON, TOML,
or YAML and are applied by the editor preview and model import tasks; the field
is omitted when empty, so existing scenes are unchanged.

Procedural `entities` support the same non-destructive material workflow
through an optional per-entity `material_override`:

```ron
Entity(
    id: Some("cube"),
    label: Some("Cube"),
    shape: Cube(size: (1.2, 1.2, 1.2)),
    material: "accent",
    transform: Transform(position: (0.0, 0.6, 0.0), rotation: (1.0, 0.0, 0.0, 0.0), scale: (1.0, 1.0, 1.0)),
    material_override: Some((
        base_color: Some((
            mode: Texture,
            value: (1.0, 1.0, 1.0, 1.0),
            texture: Some("Textures/marble_albedo.png"),
        )),
    )),
)
```

The entity override is sparse PBR data applied on top of the scene material
table entry by `SceneBuilder::build` and `SceneBuilder::entity_material_shader`.
It is omitted when absent, so existing procedural scenes keep their compact
form and shared material definitions stay untouched.

Scenes can author audio sources and room acoustics zones with optional entry
triggers. The types in `ignit_procgeo::scene` are backend-neutral serde data so
`procgeo` does not depend on `ignit_audio`:

```ron
audio_sources: [
    SceneAudioSource(
        id: Some("ambience"),
        label: Some("Room ambience"),
        clip: "Audio/room_ambience.wav",
        position: (30.0, 2.0, 0.0),
        bus: Ambient,
        volume: 0.5,
        looping: true,
        min_distance: 1.5,
        max_distance: 16.0,
        hrtf: (enabled: true, quality: High),
    ),
],
audio_zones: [
    SceneAudioZone(
        id: Some("audio_room"),
        shape: Box(half_extents: (5.0, 5.0, 5.0)),
        position: (30.0, 5.0, 0.0),
        acoustics: Hall,
        isolation: 0.55,
        trigger: Some(SceneAudioTrigger(
            clip: "Audio/room_enter.wav",
            mode: EveryEnter,
            volume: 0.85,
            cooldown: 0.5,
        )),
    ),
],
```

`SceneAudioSource` mirrors `AudioSource` and `PlaybackSettings` fields
(clip, position, bus, volume, playback rate, looping, spatialization,
attenuation, min/max distance, lowpass, panning, Doppler, HRTF, occlusion, and
autoplay). `SceneAudioZone` mirrors `AudioZone` (sphere radius or box half
extents, position, rotation, priority, acoustics preset, isolation,
audible-outside, enabled) plus an optional `SceneAudioTrigger` (clip, bus,
mode, volume, cooldown). All fields have documented defaults and empty lists
are omitted when serializing, so older scenes round-trip unchanged.
`SceneBuilder::add_audio_source` and `add_audio_zone` append entries.

`SceneEditorDocument` lists audio sources and zones in the outliner, exposes
their properties for inline editing (including a trigger enable toggle and
shape switching), supports duplicate/move/remove/rename, and reports missing
clips as warnings. `SceneViewport` maps authored entries onto live preview
`AudioSource` and `AudioZone`/`AudioZoneTrigger` entities with `Position` and
`Rotation`, so always-on audio markers and trigger outlines appear while
editing and are removed when the preview clears. The unified editor groups
audio source and zone positions with the shared inline vector controls.

## Unified scene documents and 2D scenes

`ignit_scene_document` defines the `SceneDocument` envelope so one file format
can describe a 3D procedural scene, a 2D scene, or a UI document, and can
reference other scene files as ordered layers:

```ron
(
    version: 1,
    kind: Scene2D,
    content: Scene2D((
        shapes: [
            (
                id: Some("ball"),
                label: Some("Ball"),
                shape: Circle,
                size: (1.0, 1.0),
                transform: (position: (2.0, 3.0), rotation: 0.0, scale: (1.0, 1.0)),
                color: (0.9, 0.2, 0.2, 1.0),
                pivot: (0.5, 0.5),
                z: 1.0,
                visible: true,
                physics: Some((motion: Dynamic, collider: Ball(radius: 0.5))),
            ),
        ],
        camera: Some((projection: Orthographic(eye: (0.0, 0.0), zoom: 64.0, near: 0.0, far: 100.0))),
        physics: Some((gravity: (0.0, -9.81), rate_hz: 60.0, pixels_per_meter: 100.0)),
    )),
    layers: [
        (
            id: "foreground",
            label: Some("Foreground"),
            path: "Scenes/foreground.ron",
            visible: true,
        ),
    ],
)
```

`version`, `kind`, `content`, and `layers` serialize through
`ignit_serialization::DocumentFormat` in RON, JSON, TOML, and YAML. `kind` is
explicit (`Scene3D`, `Scene2D`, or `Ui`) and must agree with the tagged
`content` variant. Layer paths are asset-root logical paths (forward slashes
relative to `Assets/`, no `Assets/` prefix), and vector order is the layer
order.

Loading is backward compatible:

- legacy `SceneBuilder(...)` / 3D scene files load as `Scene3D`;
- legacy `UiDocument(...)` and `.ui.<format>` files load as `Ui`;
- saving through `SceneDocument::save` always writes the canonical unified
  envelope in the destination path's format.

`ignit_scene_document::resolve_scene_document` loads a root scene through a
`SceneDocumentSource` (the global `FileManager`, an in-memory source, or a
closure) and recursively resolves every layer. It reports missing targets,
invalid logical paths, duplicate layer IDs, direct self-references, and
indirect cycles as structured `SceneDocumentError` values. Hidden/invisible
layers are still resolved and validated. Resolution is pure data and has no ECS
dependency.

### Sparse overlays for code-built scenes

Apps that build a `SceneBuilder` or `Scene2D` in code can still persist editor
edits without exporting the whole scene. `SceneOverlaySource` pairs the
code-built base `SceneDocument` with a logical overlay path such as
`Scenes/game.overlay.ron`. Both the runtime and the editor resolve the source
through the same API, which applies a `SceneOverlay` when the file exists and
returns the base unchanged when it does not.

`SceneOverlay` is sparse and keyed by stable item IDs. Overrides replace a
complete item record, additions introduce items that were not in the base, and
removals are explicit tombstones; omitted items inherit from code. Scene
settings use `OverlaySetting::{Inherit, Set, Clear}` so "unchanged" and
"remove" stay distinct. Addressable items must have unique stable IDs, and
overlays apply to the root base scene before nested layers are composed.

Overlay application is intentionally forgiving about code changes. If an
override targets an item that no longer exists in the base, it is ignored with
a diagnostic instead of resurrecting the item; additions stay additions and
removals stay tombstones. Reverting an item to code is therefore represented by
dropping its override or tombstone, not by copying its old record back.

The editor opens the effective scene through the regular 3D or 2D editor, but
an overlay-backed document saves only `SceneOverlay::diff(base, current)` to its
path. Untouched base items stay absent from the file, so later code changes to
them are picked up automatically. An overlay document saves an empty overlay
when nothing changed. Full scene saving remains available for ordinary scene
documents, which is how a generated scene can be promoted to a standalone RON
scene.

The 2D payload lives in `ignit_2d::document` as `Scene2D`: shapes
(`Rect`, `Triangle`, `Circle`, `Polygon`), extents, pivot, transform, color, z
order, visibility, optional clip rectangle, optional per-shape physics
declarations (`Static`/`Dynamic`/`Kinematic` bodies and auto/explicit
colliders), optional camera, and optional physics world settings. The geometry
matches `ignit_2d::ShapeGeometry` and `Shape2D` pivot/collider semantics.
`Scene2DTransform` converts to and from `ignit_math::Transform2D`;
`Scene2DCamera` converts to and from `Camera2D`; `Shape2D` and
`Camera2DComponent` conversions live in `ignit_ecs_bridge::scene_2d`; and
`RigidBody2D`, `Collider2D`, and `PhysicsModule2D` conversions live in
`ignit_physics_2d::scene_2d`, keeping Rapier out of the document model.

`Scene2DEditorDocument` implements `ignit_editor::EditorDocument` for unified
2D scenes. It exposes shapes plus optional camera and physics rows in the
outliner, property descriptors for geometry/transform/color/visibility/z/
physics/camera settings, add/remove/duplicate/move commands, selection,
diagnostics, snapshot undo/redo, and `save_to`/`load` through `SceneDocument`.
It is a reusable document type; the shared editor shell can open it alongside
the 3D and UI documents without the headless schema depending on the editor
application module.


### 2D editor viewport and scene layer previews

`Scene2DEditorDocument` tabs render through the shared `ignit_app::Scene2DModule`
layer and `Extract2DSystem`. The editor inserts those systems only when the app
did not already register `Scene2DModule` (so a 2D game with the editor overlay
does not duplicate extraction). Each rendered shape spawns preview `Shape2D` and
`Transform2D` entities and a private `Camera2DComponent`/`ActiveCamera2D`;
switching tabs or hiding the editor clears them and the extracted batch. Shapes
and groups support multi-selection, nested parent hierarchies with resolved world
transforms, pivot/clip/collider/contact-threshold properties, a scene background,
and undoable Add 2D Shape / camera / physics / group actions exposed from the
Scene window's Add Group button and the Add 2D Shape dialog's 2D scene buttons.
The Scene outliner right-click context menu exposes Add Shape, Add Group, Group
Selection / Group Together, Ungroup, Move to Root, Move into `<group>`,
Duplicate, and Delete for both 2D and 3D scenes. New shapes parent into the
selected group (or the selected child's group) so repeated adds stay in the
group; grouping, reparenting, and ungrouping preserve world transforms. The 2D viewport
draws Move/Rotate/Scale gizmo handles with World/Local orientation, full shape
outlines, direct drag transforms, Ctrl snapping, modal `G`/`R`/`S` transforms
with HUD/axis/numeric input, `F` framing, and `P` isolation. The editor and
scene camera modes (`C` or View → Scene Camera) preview authored orthographic
and perspective cameras live, and picking/dragging use the active camera. The
`World2DLayer` also respects `SceneViewportRect`, so docked/floating editor
viewports clip and center 2D content correctly. The optional `Scene2DViewport`
resource narrows the 2D render target to a normalized inset of the base scene
viewport; a 2D layer nested under a 3D scene composes into a separate overlay
and the editor renders it in a bottom-right corner inset with the nested
camera/background, outlined in the viewport while the 3D scene fills the rest.
Authored collider/sensor markers
are always drawn; when built with the `physics2d` feature, an isolated preview
world supports Play/Pause/Reset/Step without mutating the document. The
viewport toolbar's atom-icon physics preview toggle enables or disables that preview next to the
transform and orientation controls, and Scene → Enable Physics Preview mirrors
it for both 2D and 3D scenes. The 2D orientation toolbar sizes itself for the
two visible World/Local buttons instead of leaving space for the hidden View
button. The scene camera marker is shown only while the camera is selected in
the editor camera mode, so it does not appear as a stray selection box.

Hiding the editor or switching the centre view away from a scene clears the 2D
selection outline, camera marker, screen markers, background, and preview batch,
so no 2D debug outlines leak into the 3D game when the editor is toggled off.
For 3D scene documents with physics declarations, enabling the viewport Physics
toggle (or Scene → Enable Physics Preview) builds an isolated `PhysicsWorld3D`
preview behind the `physics3d` feature; simulated poses update preview model
instances only and disabling restores the authored transforms. When the host
world already has live 3D physics bodies (for example the all-in-one physics
room), the editor pauses automatic stepping while visible and the same toggle
pauses or resumes the host simulation through `PhysicsPaused3D` instead.

For 3D and 2D scene tabs, `SceneEditorDocument` and `Scene2DEditorDocument`
preserve the document's ordered `SceneLayer` list and expose each layer as an
outliner row plus ID, label, path, and visibility properties; duplicate,
move-up/down, and delete use the normal structural commands. Dragging a UI scene
asset from Project Explorer onto an active 3D/2D scene viewport opens a layer
compatibility check, rejects missing/duplicate/invalid paths through the shared
validator, and adds the layer as one undoable edit. On each active scene
revision, `ignit_scene_document` resolves the layers from the document plus
asset sources and spawns visible UI layers via
`ignit_ui::spawn_document_with_prefix`; matching-kind 3D layers are flattened
with scoped child IDs, remapped materials, source metadata, and diagnostics,
while a 2D layer under a 3D root composes into `ComposedScene::scene_2d` (using
that layer's camera, background, and physics settings) for the corner inset
preview; a 3D layer under a 2D root is rejected with a diagnostic. Root
cameras/environments/physics/background win for matching-kind layers, and the
editor preview includes nested content. Nested picks select
their owning layer row and double-click opens the child document; Scene →
Reload Layers re-resolves changes. Layer node IDs are namespaced with the layer
index, root views are fitted to the current viewport with `UiView::fit_in` and
ordered below the editor chrome, and hidden or removed layers despawn their
roots through the `editor_app_scene_ui_layers` document name. Runtime games use
the same resolver and `spawn_resolved_ui_layers` helper and can consume the
composer in runtime loaders (the all-in-one example controller skips marked
cameras, so WASD and mouse look never move the scene viewport camera twice while
an in-game editor overlay owns the pointer.

## Model preview

`ignit_scene_editor::preview` provides the headless model/material inspection
data used by the Model Preview panel. `inspect_model` imports a glTF asset and
reports mesh parts, vertex/triangle counts, material slots, world bounds, and
non-fatal errors. `ModelPreviewData::suggested_transform` produces an
import-adjustment transform that fits an asset to a uniform target size with
its base on the ground, covering import-size and offset corrections without
modifying the source file.

The unified editor exposes this through the dockable **Model Preview** panel
(`View → Model Preview` or the Scene outliner **Preview** button). Selecting a glTF
model in the Scene panel shows its path, geometry counts, size, bounds, import
adjustments, scene placement, material overrides, and import warnings.
Selecting a procedural scene entity instead shows its material slot and lets
the same PBR channel editor inspect and override that entity's material
without changing the shared scene material table. The panel can:

- edit non-destructive import adjustments: position XYZ, rotation XYZ in
  degrees, and target size XYZ; `Fit Size` scales each axis of
  `import_adjustments` to the target size while preserving its placement and
  rotation, and `Reset Import Adjustments` restores identity adjustments;
- edit scene placement separately with `Place at View Target`, which moves the
  scene transform to the orbit pivot or free-flight target, and `Reset Scene
  Transform`, which resets only the scene placement transform;
- isolate the selected model and focus the viewport camera on it; the button
  reads **Isolate Selected** and switches to **Show All** while active, and an
  inline hint explains that isolation hides every other scene object until
  **Show All** or `P` restores the scene;
- select a material slot (imported glTF part/slot or the procedural entity's
  material) and inspect its effective PBR channels. Each channel is one
  compact row: channel name, Value/Texture mode dropdown, value field or
  texture-selection dropdown plus a **Browse…** button, and a 24 px texture
  thumbnail in Texture mode when a texture exists. **Browse…** opens the
  Project Explorer picker for that channel, while the dropdown remains as a
  quick fallback listing inherited, model-file, and recursively indexed texture
  assets. Hovering that thumbnail shows a 320 px preview popup
  above the docked panels near the pointer; moving away hides it. Dropdown rows
  show per-option thumbnails and full asset names; the closed selector header
  keeps a short basename so narrow dock columns do not clip it, and the open
  popup escapes the scroll viewport horizontally (with matching hit-testing)
  while remaining vertically bounded. Inherited embedded glTF textures are
  downscaled to 256 px during inspection and uploaded from `UiEmbeddedTextures`,
  while file textures use `asset:` keys; `ui_render` loads and unregisters both
  kinds as UI nodes request them. `Reset Material` clears the sparse override
  and restores the inherited material. Material edits mark both viewport-owned
  and adopted host entities dirty immediately, so adopted pure-colour scene
  materials update without waiting for the object to move.

## Adding shapes and importing models

The top of the Scene list (outliner) has **Add** and **Import Model** buttons;
`Scene → Add Shape…` and `Scene → Import Model…` open the same two separate
flows. Both dialogs are permanently floating (registered through
`UiDockState::set_non_dockable`, so they have no dock-lock toggle and stay
floating if dragged) and are raised to the front with `raise_window` when
opened.

- **Add Shape** contains a **Procedural shape** selector (Plane, Cube, UV
  Sphere, Icosphere, Cylinder, Cone, Torus, Capsule, Disk, Terrain, Grid) and
  an **Add Shape** button. Adding creates a new entity at the viewport placement
  target with a uniquely named scene material entry, selects it, and opens its
  properties in the bottom-left Object Settings panel, where its shape,
  transform, and material channels are adjusted. The shared scene material
  table is not modified.
- **Import Model** lists glTF assets discovered recursively anywhere under the
  runtime asset root (not just `Models/`), with a quick dropdown, a **Browse…**
  button that opens the Project Explorer picker, Refresh, and Import Model.
  It also carries a **Material override** channel editor using the same compact
  PBR controls and hover thumbnail preview as Model Preview, including texture
  **Browse…** buttons. Non-empty overrides are applied to every material slot
  reported by the inspected asset. The selected asset is inspected before
  adding; missing files, decoder errors, and empty geometry are rejected with a
  notification instead of creating an empty placement. A successful import is
  placed at the view target with fit corrections stored in
  `import_adjustments` and selected for adjustment. Imported animated glTF
  assets keep their skins, skeleton, animation clips, and playing animation
  player in the editor preview.

## Project Explorer and asset drag-and-drop

The Project Explorer uses a split layout: a narrow folder hierarchy tree on
the left, and a wide wrapping asset-card grid on the right. Audio assets support
inline preview: clicking an `AUD` card selects it and toggles a looping,
non-spatial preview on the `Ui` mixer bus through the public `AudioEvent` API;
the card shows a Play/Stop icon and caption with an accent border while active,
and the footer and editor status line name the playing file. Clicking another
audio card stops the previous preview entity and starts the new one, while
clicking the active card again stops it. While the clip is previewed its card
adds a compact waveform strip once decoding and analysis finish. Previews stop
and release their entity when the editor hides or closes, when the active
selection is cleared, or when the card leaves the current folder/search view.
The preview action is a safe no-op when the editor runs without an
`AudioModule`; a missing output device is handled by the audio backend's
standard unavailable status. The shared `AudioInspection` resource publishes
the previewed clip and its waveform/spectrogram analysis from `ignit_audio`
without exposing Kira types to the editor, and the F10 Audio panel renders the
detailed waveform and spectrogram for the currently previewed clip (falling
back to the selected audio source) with decoding, empty, and decode-failure
states. The tree indents
nested folders and gives folders with children a clickable `▾`/`▸` collapse
arrow (the root `Assets` arrow hides or reveals the whole tree). Directly below
the search field is a single toolbar: **Refresh** sits above the folder tree
column on the left, and one breadcrumb button per path section (for example
`Assets › Models › Character`) starts past that column above the card grid and
navigates to that path. The search field has an inline `×` clear control and
searches every file in the project regardless of the current folder. The
asset count sits bottom-left in the panel footer, and a picker bar with
**Cancel** appears while a texture slot or model import field is waiting for an
asset choice. The grid shows only the selected folder's direct children
(folder cards and file cards), avoiding recursive scans on large projects.
Cards classify assets by extension (`GLTF`, `TEX`, `SCN`, `UI`, `AUD`, `MAT`,
`FILE`); texture cards render live image previews, glTF model cards render a
cached CPU PBR thumbnail with sampled embedded albedo, metallic-roughness,
normal, occlusion, and emissive textures and fall back to their `GLTF` badge
when the model has no usable geometry, and other assets use a type badge.
Hovering an animated glTF card
plays its primary clip in the card preview by lazily rendering and caching a
loop of skinned CPU thumbnails sized from the clip duration at a 24 fps target,
then updating the stable embedded texture in place; leaving the card restores
the still thumbnail. Folder
navigation, filtering, selection, and existence checks are rebuilt
incrementally from the cached catalog. Starting a drag selects the dragged
asset visually so it cannot be confused with a previously clicked item.

On mutable backends (desktop), right-clicking a file, folder card, folder-tree
row, or empty browser area opens a context menu with **New Folder**,
**Rename**, **Delete**, **Cut**, **Copy**, and **Paste** where applicable. New
Folder and Rename open a modal name dialog; Paste moves a cut asset or copies a
copied asset into the targeted folder, and Copy stays on the clipboard
for repeated pastes. The catalog records explicit empty folders alongside asset
files so a newly created folder appears immediately and can receive cut
assets. Packaged mobile and manifest-backed web backends remain read-only and
do not open the mutation context menu.
Previews and glTF imports resolve the selected logical path through
`FileManager` asset APIs rather than reading host files directly; preloaded
manifest-backed backends can therefore answer synchronous reads on the UI
thread without blocking filesystem or network work.

Asset usage supports editor-level pointer drag-and-drop built on the shared UI
hit-testing and press/release events (no separate UI payload stack is needed):

- dragging a glTF model from the explorer over the 3D viewport imports it at
  the cursor's ground-plane intersection (falling back to the view target) with
  fit import adjustments and selects it;
- double-clicking a glTF model imports it at the view target;
- dragging a texture onto a specific material texture slot assigns and switches
  that channel to Texture mode, in either Model Preview or the Import Model
  override editor;
- dragging a texture onto the Model Preview model/material area (or the 3D
  viewport with a material selected) assigns it to the selected material's
  base-colour texture;
- unsupported combinations (models dropped on material slots, non-asset files,
  textures dropped outside a material or viewport target) are rejected with a
  status message and do not mutate the scene.

A small drag ghost follows the pointer during a drag and drops are suppressed
from triggering viewport picking or UI clicks beneath them. The Object Settings
header `×` button, `D`, or `Esc` (when no modal dialog, picker, transform, or
free-flight camera is active) clears the current object/asset selection and
hides Object Settings.

## Scene transforms and camera

Selecting an entity, model, or light draws a thin accent selection silhouette
in the 3D viewport, in addition to a GPU line/ring transform gizmo with X/Y/Z
axis handles, plane/center handles, and a primary selection marker. For mesh
objects the viewport projects the actual mesh triangles, classifies front- and
back-facing triangles in screen space, and outlines the shared edges between
them (plus open-mesh boundary edges); flat-shaded duplicated vertices are keyed
by quantized local position so shared geometric edges still collapse to the
real contour instead of a wireframe. Selected lights get a small screen-space
ring around their projected position. Silhouette edges are clipped against the
camera near plane and viewport bounds so large close-up meshes (such as a floor
the camera stands on) keep a continuous outline instead of dropping edges whose
vertices pass behind the camera. The silhouette follows live transform and
camera changes and publishes one segment list for every selected object in
multi-selection (capped at 8192 silhouette segments per frame), rendered as
bright orange-yellow anti-aliased screen-space ribbons for contrast over both
dark and bright surfaces. The gizmo uses compact screen-constant sizing
and expands each segment into a 3.2 logical-pixel screen-space ribbon in the
vertex and fragment shaders, with anti-aliased edges and round caps, so it stays
readable without growing larger as the camera moves; hovered and actively
dragged handles are highlighted. It redraws per tool: Move uses
arrow/plane/center handles, Rotate uses three orthogonal rings plus a
view-facing outer ring, and Scale uses axis markers with plane/center handles.

With multiple entities or models selected, the gizmo is anchored at the
primary selection and direct drags plus modal `G`/`R`/`S` transforms apply the
same move delta, rotation delta, or scale factor to every compatible selected
object. The selection marker stays on the primary object while each selected
object gets its own accent silhouette outline, `F` frames the combined bounds of the whole
selection, and isolation follows the primary. The
gizmo and constrained transforms use the three orientation icon buttons
(`⊕` World, `❖` Local, `○` View) in their own centered viewport panel apart
from Move/Rotate/Scale, the `Scene → Transform Orientation` submenu, and the
`4`/`5`/`6` shortcuts:

- **World** aligns handles with world X/Y/Z;
- **Local** aligns them with the selected model or entity's rotation, so a
  rotated object's up axis is model up rather than world up;
- **View** aligns them with the camera's screen-right, screen-up, and
  toward-viewer axes.

The orientation applies to gizmo drawing and hit-testing, ray drags, and
`G`/`R`/`S` axis or plane constraints. Because scene transforms store local
scale only, scaling along a non-local oriented axis projects the scale factor
onto local scale components and drops shear and rotation change.

The active tool is chosen with the centered viewport toolbar (compact `↔`, `↻`,
`↗` buttons), `Scene` menu, or `1`/`2`/`3`; the selected tool and orientation
buttons are highlighted. Hover tooltips describe each button and its shortcut.
Shape or material edits update the same realized preview entity in place rather
than spawning a replacement, so editing a shape never leaves the old object
behind. Hiding the editor or switching the centre view away from a scene clears
the gizmo line buffer, selection silhouettes, and selection marker so they cannot
leak into the running game or a UI document preview.

The same editor overlay always indicates scene sources without requiring the
debug render overlay and without replacing its full wireframe diagnostics. Live
ECS light descriptors draw compact transparent camera-facing icons at the light
position: a light bulb with rays for point lights, a `|->` symbol for
directional lights, and a flashlight for spot lights, so both authored preview
lights and host-game lights are visible. An active 3D physics backend mirrors its collider poses into
`PhysicsSourceMarkers3D`; the editor draws only sensor colliders as thin
trigger-volume outlines (cuboid, ball, capsule, or convex-hull bounds), while
other collider shapes stay in the debug render overlay. Enabled `AudioZone`
entities with an `AudioZoneTrigger` and a `Position` draw thin audio-trigger
volume outlines (sphere or rotated box) in the audio source colour.
Acoustics-only zones stay in the audio debug overlay. Authored scene audio
sources and zones spawn live preview components so these markers appear while
editing, and host entities with `AudioSource` or enabled `AudioListener`
components and a `Position` draw small camera-facing speaker-with-waves and
listener icons. Source markers stay visible when nothing is selected and are
cleared when the editor hides.

Dragging maps pointer motion to world transforms with screen-stable math:
free move uses the camera-facing basis at the object's start depth, plane
moves intersect each pointer ray with the drag-start plane anchor so two-axis
drags follow the pointer without drift, axis drags map pixels along the
projected axis with a vertical depth fallback when the axis points at the
camera, rotation tracks the pointer angle around the projected pivot (with axis
sign), and scale uses linear projected motion. Dragging a gizmo axis constrains
the edit to that axis; dragging a plane handle edits the remaining plane, and
dragging the center performs a free transform.

`G`/`R`/`S` with a scene selection starts a modal Grab, Rotate, or Scale
operation. While it is active, `X`/`Y`/`Z` constrain to an axis,
`Shift+X`/`Shift+Y`/`Shift+Z` constrain to a plane, arrow keys nudge the
transform (`Left`/`Down` decrease, `Right`/`Up` increase; default steps are
0.1 units for Move, 1° for Rotate, and 0.05 for Scale, with Shift using
larger steps), typing digits (with `.` or `-`) applies an exact numeric value,
`Enter` or a primary click confirms, `Backspace` edits the numeric entry, and
`Esc` or a secondary click cancels and restores the pre-transform snapshot. A
compact HUD above the viewport shows
the active command (for example `GX5`, `RY90°`, `S2`): incomplete/invalid input
is red, a valid active command is white, committed commands turn green, and
cancelled or completed commands disappear after a short timeout. The live
preview and Object Settings stay in sync during the gesture, and the whole
operation is one undo entry.

Single-clicking picks in the viewport and replaces the selection with the
matching outliner row; Shift-click adds the picked object and Ctrl/Cmd-click
toggles it in the selection. Shift-dragging still pans the camera once the
pointer moves past the click threshold. Double-clicking an object in the
viewport or a Scene panel row selects and frames it, matching the `F` focus
shortcut. Delete and Duplicate operate on the whole scene selection where
supported (entities, models, and lights), and hiding the editor or clearing
selection clears every selected ID. Picking casts the pointer ray
through the rendered procedural and imported meshes, using bounding-box
rejection followed by exact triangle intersection and choosing the nearest
surface hit. This keeps occluded walls behind floors and avoids broad
screen-space bounding boxes stealing clicks from nearby objects.

`P` (or `Scene → Isolate Selection`) toggles isolation for the selected scene
node, hiding other preview geometry while the viewport camera frames it.
Selecting another scene node while isolation is active follows the selection.
The Model Preview button reads **Isolate Selected** while isolation is off and
**Show All** while it is active, with an inline explanation beneath the
controls.

Numeric fields in Object Settings, the Inspector, and Model Preview support
mouse-wheel stepping and click-drag adjustment like an invisible horizontal
slider; a plain click still focuses the field for text entry. The wheel adjusts
a fraction of a step per notch, dragging spans one step per 24 logical pixels,
and holding Shift accelerates both wheel and drag by 4×. Integer properties
impose the extra field flag that rounds wheel and drag changes so they stay
whole numbers. Bounds and steps come from the property/channel metadata, and
drags stay in one undo group until release.

Color properties in the standalone UI inspector, standalone scene inspector,
unified editor Inspector, and Object Settings render a clickable color swatch
beside the hex field. Clicking the swatch opens a floating color-picker panel
anchored to the field and raised above the editor panels with an explicit paint
order. The panel contains a clickable/draggable HSV color wheel with an
indicator, a live preview swatch, editable `#RRGGBB`/`#RRGGBBAA` hex input,
RGB/HSV/HSL/HEX mode tabs, per-channel sliders with numeric text boxes for
manual entry, and an alpha slider/text box. RGB text boxes use 0–255 values;
HSV and HSL use 0–360° hue and 0–100% saturation/value/lightness. Any change
updates the property live, the field swatch, the hex field, and all mode
controls. The picker closes from its **×** button, hides with the editor chrome,
and closes automatically when the selected property disappears. The shared
implementation lives in `ignit_ui_editor::color_picker`.

Orbit mode is left-drag pan on empty space, **Shift+left-drag** or
**middle-button drag** to pan regardless of scene geometry (so a floor filling
the viewport no longer blocks camera movement), **Alt+left-drag** or
**right-button drag** to orbit, wheel zoom, and `F` focus-selection. `G` (or
the scene editor's `Fly`/`Orbit` toolbar button, or
`View → Free-flight Camera`) switches to free-flight:

- WASD moves along the view, `Q`/`E` descends and rises, and Shift boosts.
- Entering free-flight grabs and hides the cursor; mouse movement looks.
  Holding the right button also looks, which covers platforms without cursor
  constraints. `Esc` returns to orbit and restores the previous grab state.
- The wheel scales the movement speed while flying.
- `F` frames the selection without leaving free-flight. The orbit pivot and
  distance follow it, so toggling back to orbit pivots around the framed
  object with no camera jump.

`SceneViewport::controls` (`ViewportCameraControls`) holds the movement speed,
boost multiplier, look sensitivity, pitch limit, and wheel step, so hosts can
tune them in code.

The preview camera carries `ignit_ecs_bridge::EditorCamera`. The game camera
controller skips marked cameras, so WASD and mouse look never move the scene
viewport camera twice while an in-game editor overlay owns the pointer.

## Current limitations

- The floating viewport body is rectangular; the scene image is not masked to
  the window's rounded corners. 2D and owned-submission overlays stay on the
  surface rather than inside the offscreen scene texture.
- Picking raycasts actual mesh triangles for the nearest visible surface, but
  does not perform GPU occlusion queries or face backface/double-sided shader
  rules.
- UV tools are not implemented yet: materials use the mesh's authored glTF UVs
  or Procedural Geometry's generated UVs. There is no UV unwrap/seam editor or
  per-channel UV tiling/offset control yet.
- Per-selection editor wireframe was removed from Model Preview; wireframe
  rendering remains available as the global debug-render setting in Quick
  Settings and the Rendering panel.
- Project Explorer renders glTF thumbnails with a small CPU PBR rasterizer from
  imported geometry and embedded albedo, metallic-roughness, normal, occlusion,
  and emissive textures; file-backed material textures are approximated with
  material factors, hover animation previews play the first animation clip
  only, and non-audio non-texture asset kinds still use type badges. Audio
  previews loop until explicitly stopped or hidden; they do not scrub, and
  decode failures are shown in the Audio panel rather than inline on the card.
  The card waveform is a static analysis strip, not a live playhead.
- The transform gizmo supports World, Local, and View orientations. Picking
  uses mesh triangles in their stored geometry, so baked/skinned imported
  meshes are not deformed by animation during picking; scaling along a
  world/view axis on a rotated object approximates local scale without shear.
- Material overrides edit standard PBR channel layouts. Imported embedded
  textures remain inherited unless replaced by an asset texture file; arbitrary
  custom material shaders are left untouched.
- The unified editor does not yet implement native file open dialogs. It opens
  the single path supplied in `EditorAppSettings::initial_document` and opens
  additional scene/UI/2D documents from Project Explorer; an OS picker can be
  added later on top of the same mode/loader entry point.
- Nested 3D layer content is composited read-only in the parent viewport, and
  nested 2D content under a 3D root is composited into a bottom-right corner
  inset; selecting it chooses the owning layer row and double-click opens the
  child document. Layer files are not hot-reloaded by a watcher; use Scene →
  Reload Layers or reopen/save the child document. Scene layers are additive and
  do not carry per-layer placement transforms.
- The 2D editor transforms use TRS composition; non-uniform parent scale with a
  rotated child approximates shear component-wise. Live 2D physics preview
  requires the `physics2d` feature and writes simulated poses only to preview
  transforms, not authored scene data. Live 3D physics preview requires the
  `physics3d` feature and edits only preview model instances; scenes without
  physics declarations report that no bodies were found.
- Free-flight selection needs a visible pointer: while the cursor is grabbed,
  clicks do not pick a scene entity.


## Quick settings

Debug overlay settings live in the searchable quick settings menu, opened and
closed with the physical backquote key (`` ` ``) or the controller `L1+R1`
chord. The menu is modal: while open it owns keyboard, pointer, wheel, and
gamepad input so gameplay and editor shortcuts do not fire through it.

- Type to fuzzy-filter by label, section, or tags (for example `Sphere bounds`
  or `Model wireframes`).
- `Up`/`Down` (or the D-pad/left stick) selects a row; `Enter`/`A` toggles a
  boolean or advances a choice; `Left`/`Right` changes a choice.
- Mouse hover selects a row, clicking a row toggles it or selects the clicked
  radio option, and the wheel scrolls the list. Clicking outside the panel
  closes the menu. Selection follows the visible edge with minimal scrolling
  instead of recentering on every hover.
- `Esc`, `B`/East, or `Start` closes the menu; `L1+R1` toggles it. The footer
  keeps compact keyboard and controller hint lines visible.
- Enabling a category setting (for example model bounds or physics colliders)
  automatically enables that overlay's master switch.

The panel centres in the current window and shrinks to fit smaller windows.
Boolean rows use the normal toggle switch; choice rows use a horizontal radio
group. The first pass registers every debug overlay setting, grouped into
**Debug render overlay** (master, model bounds Off/Spheres/Boxes/Both, frustum,
lights, wireframe, grid/axes, shadow frusta, selection, skeleton bones, skin
weights),
**Physics 3D**, **Physics 2D**, **Audio**, and **UI debug** (master plus
categories). The Rendering panel mirrors the same subsections and toggles.

Plain keys are unchanged: `F1` toggles the editor/debug UI and `F2`–`F7` and
`F10` toggle panels. The older modifier+F debug-overlay shortcut families and
the culling-frustum freeze shortcut are removed.
