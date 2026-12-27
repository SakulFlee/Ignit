# Writing a module

A module is the main way to add behaviour to an Ignit app. It is any type that
implements `ignit::app::Module`: a plugin that contributes ECS state, systems,
and optionally overlays and UI work.

## A minimal module

```rust,no_run
# extern crate ignit;
use ignit::app::{AppSettings, Module};
use ignit::ecs::{System, World};

struct MyGame;

impl Module for MyGame {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        let camera = ecs.spawn_entity();
        // Attach descriptors/resources here, then return the systems that
        // should run every frame.
        vec![]
    }
}

fn main() {
    let event_loop = ignit::winit::event_loop::EventLoop::builder()
        .build()
        .expect("event loop");
    ignit::app::App::new()
        .add_module(MyGame)
        .liftoff(event_loop, AppSettings::default())
        .expect("run");
}
```

`setup` runs once after the GPU device and queue exist. Spawn entities, attach
components, insert resources, and return the systems the module wants in the
game schedule. The runtime merges every module's systems into one schedule; see
[Schedules and the frame](../concepts/schedules.md).

## Ordering

Modules are combined in registration order. There is no implicit dependency
resolution, so register infrastructure before gameplay that uses it:

```rust,no_run
# extern crate ignit;
# use std::sync::{Arc, Mutex};
# use ignit::app::{App, AppSettings, Module};
# use ignit::audio::AudioModule;
# use ignit::physics_3d::PhysicsModule3D;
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
# let text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));
# let event_loop = ignit::winit::event_loop::EventLoop::builder()
#     .build()
#     .expect("event loop");
# let settings = AppSettings::default();
App::new()
    .add_module(UiRenderModule::new(text))
    .add_module(PhysicsModule3D::new())
    .add_module(AudioModule::new())
    .add_module(MyGame)
    .liftoff(event_loop, settings)
    .expect("run");
```

Systems within a module and across modules live in the same game schedule.
Systems that touch conflicting components run in registration order; independent
systems may run in parallel. Design components so unrelated systems do not write
the same data, or provide explicit ordering where a sequence matters.

## The rest of the trait

| Method | Use it for |
|--------|------------|
| `register_overlays` | Adding a `LayerRenderer` after `setup`; see [Custom overlays and render layers](overlays.md) |
| `ui_systems` | Work that needs `&mut World` in the UI phase before gameplay — reconciliation, layout, focus, draw lists |
| `save_state` / `restore_state` / `clear_state` | Persisting state across app suspension or process death |

`save_state` is called when the app is paused or backgrounded, since the process
may be killed at any time. `restore_state` runs once on a fresh start, and
`clear_state` runs on a clean exit. Persist through the file manager so the
state lands in platform-appropriate storage and never in `Assets/`.

## Working with the world

Inside `setup` you receive `&mut World` and can make immediate structural
changes. Inside systems you receive shared access and queue changes through
`Commands`:

```rust
# extern crate ignit;
use ignit::ecs::{Commands, ComponentAccess, System, World};

struct Spawner {
    access: ComponentAccess,
}

impl Spawner {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new(),
        }
    }
}

impl System for Spawner {
    fn name(&self) -> &str {
        "spawner"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, _world: &World, commands: &mut Commands) {
        commands.spawn_entity();
    }
}
```

For a system that only reads components or resources, a plain function or
closure is shorter. Use a custom `System` when it needs its own state or a
hand-written access set.

See [The ECS is the engine](../concepts/ecs.md) for components, queries,
resources, events, and bundles. The [Cookbook](../cookbook/index.html) has the
complete patterns for [writing a system](../cookbook/systems.md),
[changing the world from one](../cookbook/commands.md), and
[keeping entity handles](../cookbook/entity-handles.md).

## Feature modules as examples

Most of the engine is written as modules. Reading how they are assembled is the
best reference:

- `AudioModule` installs the mixer resources and `AudioSystem`; see
  [Audio overview](../audio/index.html).
- `PhysicsModule2D` / `PhysicsModule3D` install the physics world, diagnostics,
  and one frame system; see [Physics overview](../physics/index.html).
- `UiRenderModule` installs the UI resources, overlay renderer, and UI phase
  systems; see [UI overview](../ui/index.html).
- `DebugUiModule` and `EditorAppModule` show overlay-style modules that can be
  rendered above the game.

The API reference for the trait is
[`Module`](https://docs.rs/ignit/latest/ignit/app/trait.Module.html).
