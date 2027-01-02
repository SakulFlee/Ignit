# Ignit UI authoring

The v1.7 UI is ECS-native and document-first. It replaces iced for application
UI and keeps a parseable boundary between layout, text, rendering, and runtime
input.

## Crates

| Crate | Responsibility |
|---|---|
| `ignit_ui` | Nodes, forest, Taffy layout, themes, documents, focus, input routing, events, widgets |
| `ignit_ui_text` | cosmic-text shaping, RON-independent text cache, R8 alpha atlas, editing model |
| `ignit_ui_render` | wgpu batching, scissor clipping, textures, glyphs, `UiLayerRenderer`, UI phase |
| `ignit_app` | `UiSchedule`/`UiSystem` hook and generic input capture |
| `ignit_editor` | Headless editor shell: documents, selection, properties, panels, snapshot undo/redo |
| `ignit_ui_editor` | WYSIWYG `.ui.*` editor: outliner, canvas, inspector, theme editor, docking |
| `ignit_debug_ui` | ECS-native debug overlay: panels, editor widgets, mobile toggle |

The facade re-exports them as `ignit::ui`, `ignit::ui_text`,
`ignit::ui_render`, `ignit::editor`, and `ignit::ui_editor`.

## Code-authored UI

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ui::{
    UiAction, UiBuilder, UiDocumentNode, UiLayout, UiStyle, UiTextStyle, UiView,
    UiWidgetSpec,
};

let mut world = World::new();
let mut root = UiDocumentNode::new("hud")
    .layout(UiLayout::column().width_full().height_full().padding(16.0).gap(8.0))
    .style(UiStyle::default().background(ignit::ui::UiColor::token("bg")))
    .child(
        UiDocumentNode::new("title")
            .text("Settings")
            .style(UiStyle::default().padding_text(UiTextStyle {
                size: 24.0,
                weight: 600,
                ..Default::default()
            })),
    )
    .child(
        UiDocumentNode::new("apply")
            .layout(UiLayout::default().size(140.0, 36.0))
            .text("Apply")
            .widget(UiWidgetSpec::Button { label: "Apply".into() })
            .action(UiAction::new("apply"))
            .focusable()
            .style(UiStyle::default().class("panel")),
    );
root.view = Some(UiView::new(1280.0, 720.0));

let handles = UiBuilder::new().root(root).build(&mut world).expect("build UI");
handles[0].set_text(&mut world, "Updated at runtime");
```

Widgets are ordinary nodes with a `UiWidget` component. They emit semantic
`UiEvent::ValueChanged`/`Action` values; do not store callbacks in components.

## Documents and formats

Documents are versioned, use stable `UiId`s, and preserve state across reloads.
They are stored as RON, JSON, TOML, or YAML. The file extension selects the
parser:

| Extension | Format |
|-----------|--------|
| `.ron` | RON |
| `.json` | JSON |
| `.toml` | TOML |
| `.yaml`, `.yml` | YAML |

RON remains canonical and is the fallback for unknown or missing extensions.
The same document can be written in any format:

```ron
(
    version: 1,
    roots: [
        (
            id: "hud",
            view: Some((size: (width: 800.0, height: 600.0), scale: 1.0, order: 0, visible: true, modal: false)),
            layout: (display: Flex, direction: Column, width: Length(800.0), height: Length(600.0), padding: (left: Length(16.0), right: Length(16.0), top: Length(16.0), bottom: Length(16.0)), gap: (width: Length(8.0), height: Length(8.0))),
            style: (background: Some(Token("bg"))),
            children: [
                (id: "title", layout: (display: Flex, direction: Column, width: Auto, height: Auto), text: Some((value: "Hello"))),
            ],
        ),
    ],
)
```

```json
{
  "version": 1,
  "roots": [
    {
      "id": "hud",
      "view": {
        "size": { "width": 800.0, "height": 600.0 },
        "scale": 1.0,
        "order": 0,
        "visible": true,
        "modal": false
      },
      "layout": {
        "display": "Flex",
        "direction": "Column",
        "width": { "Length": 800.0 },
        "height": { "Length": 600.0 }
      },
      "style": { "background": { "Token": "bg" } },
      "children": [
        { "id": "title", "text": { "value": "Hello" } }
      ]
    }
  ]
}
```

Omitted struct fields use their `Default` values. `UiColor` is either
`Rgba([r, g, b, a])` or `Token("name")`.

TOML represents nested nodes with nested arrays of tables and enum variants as
tables; it has no null, so optional fields are simply omitted. YAML is usually
the most compact text form for deep trees.

Load with `UiDocument::from_source(source, format)` or `UiDocument::from_ron`.
For assets use `ignit_ui::load_document` and `reload_document`, which detect the
format from the asset path. Save with `to_source` or `to_ron`. Desktop hot
reload compares the asset mtime and restores scroll offsets, text values, and
focus by ID.

## Themes and classes

A theme contains token maps for colors, typography, spacing, radii, borders,
shadows, and motion, plus style classes.

- Inline node styles override class base values.
- Hovered/pressed/focused/disabled state patches override both.
- `UiThemeScope` on an ancestor selects a named theme and inherits classes down
  the subtree.
- `set_color` bumps only the paint revision; layout is skipped.
- `set_spacing`, `set_typography`, and `set_class` bump the layout revision.

```rust
# extern crate ignit;
use ignit::ui::{UiColor, UiStyleClass, UiStylePatch, UiTheme};

let mut theme = UiTheme::default();
theme.set_color("accent", [0.3, 0.7, 1.0, 1.0]);
theme.set_spacing("lg", 20.0);
theme.set_class("danger", UiStyleClass {
    style: UiStylePatch { background: Some(UiColor::token("danger")), ..Default::default() },
    ..Default::default()
});
```

## Runtime phase

`UiRenderModule` installs both the overlay renderer and the UI update system.

Per frame:

1. window events are forwarded to `WindowEventQueue`;
2. gamepads are polled;
3. the core schedule updates time;
4. the `UiSchedule` runs with `&mut World`:
   reconcile → resolve styles → layout if dirty → hit-test/route → focus and
   keyboard navigation → widget state → draw list;
5. deferred game touch/wheel input is filtered by generic
   `InputCapture`;
6. a focused text field clears game keyboard input;
7. `InputSnapshot` is published;
8. the game schedule runs.

Game systems therefore see same-frame `UiEvent`s and capture masks.

## Scale factor

`WindowScaleFactor` is updated from winit. Root `UiView.size` is set from the
physical window size divided by the factor, and `UiView.scale` drives the
renderer's logical-to-physical transform. Text is shaped and rasterized at the
scaled size by `ignit_ui_text`; glyph quads are snapped to physical pixels
after the root transform and the atlas is sampled linearly, keeping fractional
display scales and preview zooms crisp. Winit cursor, touch, and pixel-scroll
deltas arrive in physical pixels and are converted to logical UI units before
they reach `UiInputState`; gameplay `InputState` and `CursorPosition` stay
physical. Window scale-factor changes refresh root views even when no separate
resize event follows.

## Showcase

```bash
cd Examples/ui && cargo run
# or: cargo run -p template_ui
```

The example covers code and RON screens, theme switching, resize, buttons,
toggle/checkbox, slider, progress, single- and multi-line text editing with
clipboard, dropdown, tabs, collapsible, scroll list, a resizable floating
window, modal, sparkline, and notifications.

Open dropdown lists flip above their header when there is more room there,
clamp their height to the surrounding scroll viewport, and scroll with the
wheel; the options stay reachable inside short panels.

Scroll containers with overflowing content paint a themed vertical scrollbar
track and thumb at their right edge; the thumb tracks the current scroll offset
and moves as the list scrolls. The scrollbar is an overlay and does not change
content layout.

## Editor and docking (v1.8)

`ignit_editor` is a headless shell. Editors implement `EditorDocument` for their
own model; the shell owns the document list, selection, outliner, property
descriptors, panel registry, project layout, and snapshot-based undo/redo.

`ignit_ui_editor` implements that trait for `UiDocument` and is built with the
same UI stack as the game. The preview uses `spawn_document`, so the editor and
the running game materialize documents through the same path. Register
`UiRenderModule` before `UiEditorModule`; the unified app lives in
`Examples/editor`.

Dock layouts are a `UiDockLayout` tree of `Split`, `Tabs`, `Leaf`, and `Empty`
nodes. The scene viewport is the reserved `UiId` `__ignit_viewport`
(`UiDockNode::viewport()`), so it behaves like any other dock item: it can share
a tab group with panels, be dragged between leaves, and be closed and reopened.
`UiDockLayout::viewport_mode` records whether it is `Docked`, `Floating`, or
`Closed`; persisted v1.7 layouts with `Leaf { window: None }` migrate on load.
Docking is opt-in: insert or enable a `UiDockState`; otherwise floating windows
keep the full-window scene path and the debug overlay keeps its floating layout.
The UI phase publishes `UiViewportRect`, `ignit_ui_render` converts it to the
physical `SceneViewport` resource, and `ignit_app` applies the camera aspect and
the renderer viewport. The surface outside an inset viewport is cleared to the
active theme's `bg` colour; with the viewport tab closed or inactive the scene
passes are skipped (`SceneViewport::visible` is false) while UI still draws.

When `UiDockState::floating_viewport` is enabled, undocking the viewport opens a
dock-owned floating window and the scene renders into an offscreen color target
that the UI samples through the reserved `__ignit_scene_viewport` texture. The
editor app exposes the toggle as **View > Viewport**; the standalone editors
add a toolbar button.

```rust
# extern crate ignit;
use ignit::ui::{UiDockAxis, UiDockLayout, UiDockNode, UiDockState};

let layout = UiDockLayout::new(UiDockNode::split_with(
    UiDockAxis::Horizontal,
    0.22,
    UiDockNode::tabs(["outliner", "themes"]),
    UiDockNode::split_with(
        UiDockAxis::Horizontal,
        0.76,
        UiDockNode::viewport(),
        UiDockNode::tabs(["inspector"]),
    ),
));
let mut dock = UiDockState::new(layout);
dock.host = Some("editor_root".into());
```

Drag a floating-window title onto the viewport edge or another dock panel to
dock it, drag a floating window's edges or corners to resize it, drag splitters
to resize, middle-click or Ctrl-click a tab to close it, and drag tabs to
reorder. Every docked window has a close (X) button:
single windows keep it in their title bar, and tab groups draw one at the right
edge of the active tab (plus any hovered tab). Floating windows keep the same
title-bar button, even when docking is disabled. Closing a tab also closes its
window instead of leaving it floating behind the panel. Layouts serialize with
`to_source`/`from_source` (the RON wrappers remain); `restore`/`save_if_dirty`
persist them through the file manager and detect the format from the path.

The padlock in a floating window's title bar pins the window: dropping it on a
dock target keeps it floating. Holding Ctrl, Shift, Alt, or Super while the drag
is released does the same without changing the window. The modifier mask is
`UiDockState::no_dock_modifiers`, and pinned windows are stored in
`UiDockLayout::locked`, so they persist with the layout. A pinned window can
still be dragged out of a dock, and reopening a pinned editor panel restores it
floating instead of returning it to the dock.

The pointer changes to the matching resize cursor over dock splitters and over
the edges and corners of free-floating windows. The UI editor canvas shows the
diagonal resize cursor over the bottom-right grip of the node under the pointer.

Drops resolve against what is visible. A floating window, the floating viewport
included, is opaque to the dock tree under it: releasing another window over one
only docks at the game-window edge (full width or height) or leaves the window
floating, so a drop never targets a panel hidden behind a window. The drop hint
paints above floating windows, fills the region that will receive the window,
and outlines the dragged window when the drop would detach it. Presses on a
floating window never reach the splitters or tab strips painted below it, and a
lost mouse-up cancels the drag instead of leaving the window pinned to the
pointer.

The viewport carries a tab strip, so its
“Viewport” tab can be dragged to another leaf or off the dock to float it;
**View > Viewport** and **View > Float Viewport** (or the standalone toolbar
button) close, reopen, and float it without dragging.

## Known limits

- IME composition UI, accessibility, gamepad spatial navigation, and offscreen
  damage caching are out of scope.
- RichText spans, nine-slice widgets, and full list virtualization are not
  complete; the generic text/image/list paths cover the basic cases.
- `TextBox` supports multi-line editing with wrapped rows and vertical
  scrolling. IME composition and accessibility stay deferred.
- The debug UI uses the same stack as application UI; there is no second overlay backend.
