# Schedules and the frame

An Ignit frame runs in a fixed order: input is gathered, the UI phase and
gameplay systems run, then the renderer realizes resources and draws the scene.
Knowing the order tells you where your systems should live and what data they
can rely on.

## Building an application

`App` is a builder. Each added `Module` is a plugin that contributes world state
and systems; `liftoff` builds the runtime and starts the event loop.

```rust,no_run
# extern crate ignit;
# use ignit::app::{App, AppSettings, Module};
# use ignit::audio::AudioModule;
# use ignit::physics_3d::PhysicsModule3D;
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
App::new()
    .add_module(MyGame)
    .add_module(PhysicsModule3D::new())
    .add_module(AudioModule::new())
    .liftoff(event_loop, AppSettings::default())
    .expect("run");
```

Modules are combined in registration order. There is no implicit dependency
resolution, so register infrastructure (UI, physics, audio, debug overlays)
before the gameplay module that uses it.

## The `Module` trait

| Method | When | Purpose |
|--------|------|---------|
| `setup` | once, after the device and queue exist | Spawn entities, insert resources, return `Vec<Box<dyn System>>` |
| `register_overlays` | once, after `setup` | Add `LayerRenderer`s to the render pipeline |
| `ui_systems` | every frame, before the game schedule | Reconcile layout, route input, build UI draw lists with `&mut World` |
| `save_state` | on pause/background | Persist state that must survive process death |
| `restore_state` | once on cold start | Restore what `save_state` wrote |
| `clear_state` | on clean exit | Remove persisted state |

`setup` is the only required method and is where most modules do their work.
See [Writing a module](../extending/writing-a-module.md) for a walkthrough.

## Systems and commands

Systems are functions over component references or closures, or structs
implementing `System`. The ECS inspects the access set, batches systems that do
not conflict, and runs each batch in parallel with rayon. Systems in the same
batch must not touch the same components.

```rust
# extern crate ignit;
#[derive(Debug, Clone)]
struct Position(f32);

#[derive(Debug)]
struct Velocity(f32);

fn integrate(position: &mut Position, velocity: &Velocity) {
    position.0 += velocity.0;
}
```

Systems run with shared access to the world, so structural changes go through
`Commands` and are flushed after the schedule:

```rust
# extern crate ignit;
use ignit::ecs::{Commands, Entity};

#[derive(Debug)]
struct Health(u32);

let entity = Entity::new(0, 0);
let mut commands = Commands::new();
commands.attach_component(&entity, Health(100));
let spawned = commands.spawn_entity();
```

`Commands` queues spawning entities and bundles, attaching and detaching
components, and despawning. Order is preserved within one command buffer.

A system can run less often than the frame rate with
`Schedule::add_system_with_interval`, or via `add_low_priority_system`, which
runs once a second. The first tick always runs and missed ticks are dropped.
`Schedule::run` ignores intervals; the runtime passes frame time so they apply.

## Update order

Each logical update:

1. tick timers and write `DeltaTime` / `TotalTime`,
2. clear input capture and let overlays process window events,
3. poll gamepads,
4. run the core schedule (time and environment bookkeeping),
5. run the UI phase (`UiSchedule`, with `&mut World`),
6. apply deferred touch and wheel input, route capture, mask focused-text
   keyboard input,
7. snapshot input into the ECS,
8. poll the glTF importer,
9. run the game schedule — every module's systems in registration order, with
   conflict batching,
10. process engine events and flush commands.

Gameplay systems therefore see a stable input snapshot for the whole frame, and
UI systems run before gameplay so they can claim input first.

## Redraw

Each redraw is separate from the update tick (a frame may redraw more than once,
or not at all when idle). The runtime applies pending camera commands and docked
viewport state, realizes cameras, lights, environments, and models, advances
animation and CPU skinning, staggers shadow updates, culls instances, extracts
the render scene, records compute work, and draws the layers.

```mermaid
flowchart TB
    Update["Update tick"] --> Core["Core schedule"]
    Core --> UI["UI phase"]
    UI --> Input["Input snapshot"]
    Input --> Game["Game schedule"]
    Game --> Events["Flush commands + events"]
    Events --> Redraw["Redraw"]
    Redraw --> Realize["Realize descriptors"]
    Realize --> Extract["Animate, cull, extract scene"]
    Extract --> Passes["Shadow, skybox, models, overlays, UI, post"]
    Passes --> Present["Present"]
```

## Three schedules

| Schedule | Executor | Used for |
|----------|----------|----------|
| Core | engine systems | Frame timing, sky clock, bookkeeping that must precede UI and gameplay |
| UI phase (`UiSchedule`) | sequential `&mut World` systems | Reconcile, layout, hit-testing, focus, draw-list construction |
| Game | conflict-batched `System`s | Everything modules return from `setup`: gameplay and engine features |

The game schedule is the only parallel one. Use `ui_systems` only when a system
needs full `&mut World` access during the UI phase; normal gameplay belongs in
the game schedule.

## Further reading

- [The ECS is the engine](ecs.md) for the data model, systems, and queries.
- [Write a system](../cookbook/systems.md) and
  [Change the world from a system](../cookbook/commands.md) for concrete
  registration and command patterns.
- [Descriptors and realization](descriptors.md) for what happens during redraw
  preparation.
- API reference:
  [`Module`](https://docs.rs/ignit/latest/ignit/app/trait.Module.html),
  [`Schedule`](https://docs.rs/ignit/latest/ignit/ecs/struct.Schedule.html).
