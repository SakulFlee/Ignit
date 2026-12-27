# UI overview

Ignit has one UI stack, used for both application UI and the debug/editor
overlays. It is ECS-native and renderer-agnostic: the core owns nodes, layout,
themes, documents, focus, input routing, and widgets; separate crates handle
text shaping, rendering, and the editors. There is no second widget or overlay
backend.

| Crate | Role |
|-------|------|
| `ignit_ui` | Nodes, Taffy layout, themes, documents, focus, input routing, widgets, docking, menus |
| `ignit_ui_text` | cosmic-text shaping and the R8 glyph atlas, editing state |
| `ignit_ui_render` | Batched `wgpu` overlay, scissor clipping, textures, glyphs, and the UI update phase |
| `ignit_ui_editor` | WYSIWYG editor for `.ui.*` documents |

The facade re-exports them as `ignit::ui`, `ignit::ui_text`, `ignit::ui_render`,
and `ignit::ui_editor`.

## Quick start

Add `UiRenderModule` before modules that create UI. It installs the UI phase
(`UiSchedule`) and the overlay renderer. The text engine can be shared with
other UI users such as the debug overlay:

```rust,no_run
# extern crate ignit;
# use std::sync::{Arc, Mutex};
# use ignit::app::{App, AppSettings, Module};
# use ignit::ui_render::UiRenderModule;
# struct MyGame;
# impl Module for MyGame {
#     fn setup(
#         &self,
#         _ecs: &mut ignit::ecs::World,
#         _device: &ignit::wgpu::Device,
#         _queue: &ignit::wgpu::Queue,
#     ) -> Vec<Box<dyn ignit::ecs::System>> {
#         vec![]
#     }
# }
# let event_loop = ignit::winit::event_loop::EventLoop::builder()
#     .build()
#     .expect("event loop");
# let settings = AppSettings::default();
let text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));

App::new()
    .add_module(UiRenderModule::new(text))
    .add_module(MyGame)
    .liftoff(event_loop, settings)
    .expect("run");
```

Inside a module's `setup`, initialize the UI resources once, then build
documents or nodes:

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ui::{UiDocument, UiDocumentNode, spawn_document};

let mut world = World::new();
ignit::ui::init(&mut world);

let document = UiDocument {
    roots: vec![UiDocumentNode::new("root").text("Hello, Ignit")],
    ..Default::default()
};
let roots = spawn_document(&mut world, &document, Some("hello")).unwrap();
```

Modules can also return `ui_systems`; these run with `&mut World` before the
game schedule for reconciliation, layout, input routing, focus, and draw-list
work.

## Documents and formats

A `UiDocument` is a serializable tree of `UiDocumentNode`s and is the unit of
authoring and hot reload. Documents are stored in RON, JSON, TOML, or YAML; the
file extension selects the parser and RON is canonical. `spawn_document`
validates the tree and registers roots for hot reload; `reload_document` and
`reload_changed_documents` rebuild them. Desktop hot reload compares mtimes and
restores scroll offsets, text values, and focus by stable `UiId`.

## Themes, widgets, and docking

`UiThemes` holds named `UiTheme`s with tokens for colours, typography, spacing,
radii, borders, shadows, and motion, plus style classes. Inline styles override
classes; hovered, pressed, focused, and disabled patches override both.

Widgets are ordinary nodes with a `UiWidget` component plus semantic `UiEvent`
and `UiAction` values; callbacks are not stored in components. The core
includes layout containers, text, buttons, sliders, checkboxes, tabs, dropdowns,
scroll areas, text boxes, notifications, graphs, and a menu model.

Docking is opt-in. A disabled `UiDockState` keeps the full-window scene path.
`UiDockLayout` is a tree of splits, tab groups, and leaves; the reserved
`__ignit_viewport` item holds the scene viewport and can be docked, floated,
tabbed, closed, or reopened. The UI phase publishes `UiViewportRect`; the
runtime applies the camera aspect and renderer viewport, including the offscreen
texture path for a floating viewport.

## Deep dive

[UI architecture](architecture.md) covers authoring, the document formats,
themes and classes, the runtime phase order, scale factor, editor and docking
details, and known limits. [Migrating from iced](migration.md) maps the old UI
concepts to the ECS-native stack.
