# UI

Ignit ships one UI stack, used by both application UI and the debug/editor
overlays. It is ECS-native and renderer-agnostic:

| Crate | Role |
|-------|------|
| `ignit_ui` | nodes, Taffy layout, themes, documents, focus, input routing, widgets, dock layout, menus |
| `ignit_ui_text` | cosmic-text shaping and the R8 glyph atlas |
| `ignit_ui_render` | batched `wgpu` overlay, scissor clipping, textures, glyphs, and the UI update phase |
| `ignit_ui_editor` | the WYSIWYG UI document editor |

The core never touches `wgpu` or `winit`. `ignit_app` owns the UI phase and
feeds it input; `ignit_ui_render` turns the draw list into the main submission.

## Wiring

Add `UiRenderModule` before modules that create UI. It installs the UI phase and
the overlay renderer. The text engine is shared with the debug overlay:

```text
let text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));

App::new()
    .add_module(UiRenderModule::new(text))
    .add_module(MyGame)
    .liftoff(event_loop, settings)
```

Inside a module's `setup`, initialize the UI resources once:

```rust
use ignit::ecs::World;

let mut world = World::new();
ignit::ui::init(&mut world);
```

Modules can also return `ui_systems`, which run with `&mut World` before the
game schedule. Use them for reconciliation, layout, input routing, focus, and
draw-list work that does not fit the conflict-batched game schedule.

## Documents

A `UiDocument` is a serializable tree of `UiDocumentNode`s. Documents are the
unit of authoring and hot reload, and they use the shared document-format
dispatch: RON, JSON, TOML, or YAML selected by extension, with RON canonical.

```rust
use ignit::ecs::World;
use ignit::ui::{UiDocument, UiDocumentNode, init, spawn_document};

let mut world = World::new();
init(&mut world);

let document = UiDocument {
    roots: vec![UiDocumentNode::new("root").text("Hello, Ignit")],
    ..Default::default()
};

let roots = spawn_document(&mut world, &document, Some("hello")).unwrap();
assert_eq!(roots.len(), 1);
```

`spawn_document` validates the tree, creates the nodes, and registers the roots
with the document registry so hot reload can rebuild them. Use
`reload_document` / `reload_changed_documents` when a file changes; documents are
saved back in the format of the target path.

## Themes and widgets

`UiThemes` holds named `UiTheme`s and one active theme; `UiTheme::dark()` and
`UiTheme::light()` are the built-in palettes. Styling flows from theme tokens
through `UiStyle` and is resolved into `UiResolvedStyle` during the style pass.

Widgets are components driven by `UiInputState` and `UiEvent`. The core provides
layout containers, text, buttons, sliders, checkboxes, tabs, scroll areas, graph
series, notifications, and a menu model (`UiMenuBar` / `UiMenu` / `UiMenuItem`)
with generated buttons, nested popups, outside-click/Escape dismissal, hover
submenus, and action emission.

## Docking

Docking is opt-in. A default `UiDockState` is disabled, which keeps the
full-window scene path. Enable it with `UiDockState::new` or `restore`, and set
`host` to the root UI id.

The scene viewport is the reserved `__ignit_viewport` window, so it behaves like
any dock item: it can be tabbed, moved, closed, and reopened.
`UiDockLayout::viewport_mode` records `Docked` / `Floating` / `Closed` and must
agree with the tree. The UI phase publishes `UiViewportRect`, the renderer writes
the physical `SceneViewport`, and the runtime sets the camera aspect and render
viewport from it. With `UiDockState::floating_viewport` the scene renders into an
offscreen target sampled by the UI through `__ignit_scene_viewport`.

`__ignit_viewport`, `__ignit_viewport_window`, and `__ignit_viewport_body` are
reserved ids.

## Editors

`ignit_editor` is the headless editor shell: document registry, selection and
properties, panel registry, project layout, and snapshot undo/redo.
`ignit_ui_editor` implements its `EditorDocument` for `.ui.ron`, `.ui.json`,
`.ui.toml`, and `.ui.yaml`, and renders the editor with the same UI stack.
`ignit_editor_app` combines UI and scene documents in one shell with document
tabs and per-document undo.

See [`docs/ui/README.md`](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/docs/ui/README.md)
for authoring, themes, hot reload, and the iced migration note.
