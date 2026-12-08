# Modules and schedules

`App` is a builder. Each added `Module` is a plugin that contributes world state
and systems; `liftoff` builds the runtime and starts the event loop.

```text
App::new()
    .add_module(MyGame)
    .add_module(PhysicsModule3D::new())
    .liftoff(event_loop, AppSettings::default())
```

Modules are combined in registration order. There is no implicit dependency
resolution between modules, so register infrastructure (UI, physics, debug
overlays) before the gameplay module that uses it.

## The `Module` trait

| Method | When | Purpose |
|--------|------|---------|
| `setup` | once, after the device/queue exist | spawn entities, insert resources, return systems |
| `register_overlays` | once, after `setup` | add `LayerRenderer`s to the render pipeline |
| `ui_systems` | every frame, before the game schedule | reconcile layout, route input, build UI draw lists |
| `save_state` | on pause/background | persist state that must survive process death |
| `restore_state` | once on cold start | restore what `save_state` wrote |
| `clear_state` | on clean exit | remove persisted state |

`setup` is the only required method. It receives `&mut World` plus the
`wgpu::Device` and `wgpu::Queue`, and returns `Vec<Box<dyn System>>`.

## Systems

The simplest system is a function over component references. The ECS inspects
the signature, derives the access set, and batches non-conflicting systems
together. The default executor runs each batch in parallel with rayon, so
systems in the same batch must not touch the same components.

```rust
use ignit::ecs::{Schedule, World};

#[derive(Debug, Clone, Copy)]
struct Position(f32);

#[derive(Debug, Clone, Copy)]
struct Velocity(f32);

fn integrate(position: &mut Position, velocity: &Velocity) {
    position.0 += velocity.0;
}

let mut world = World::new();
let entity = world.spawn_entity();
world.attach_component(&entity, Position(0.0)).unwrap();
world.attach_component(&entity, Velocity(2.0)).unwrap();

let mut schedule = Schedule::new();
schedule.add_system(integrate);
schedule.run(&mut world);

let store = world.get_component_store::<Position>().unwrap();
assert_eq!(store.get_component(entity.index).unwrap().0, 2.0);
```

Closures implement the same conversion. Resource access needs an explicit
marker because Rust cannot infer it from the closure alone:

```rust
use ignit::ecs::{Res, ResMut, Schedule, World};

#[derive(Debug)]
struct Score(u32);

let mut world = World::new();
world.insert_resource(Score(0));

let mut schedule = Schedule::new();
schedule.add_system::<fn(ResMut<Score>), _>(|mut score: ResMut<Score>| {
    score.0 += 10;
});
schedule.run(&mut world);

assert_eq!(world.get_resource::<Score>().unwrap().0, 10);
```

Systems can also implement the `System` trait directly when they need their own
state or a hand-written access set:

```rust
use ignit::ecs::{Commands, ComponentAccess, System, World};

struct MySystem {
    access: ComponentAccess,
}

impl MySystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<ignit::ecs_bridge::InputSnapshot>()
                .writes::<ignit::ecs_bridge::CursorGrabConfig>(),
        }
    }
}

impl System for MySystem {
    fn name(&self) -> &str {
        "my_system"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, _world: &World, _commands: &mut Commands) {
        // Read resources and queue component/resource writes.
    }
}
```

Use `ComponentAccess` honestly: it drives both batching and parallel safety.

## Deferred commands

Systems receive `&World`, so structural changes are deferred through `Commands`
and flushed after the schedule finishes:

```rust
use ignit::ecs::{Commands, World};

#[derive(Debug)]
struct Health(u32);

let mut world = World::new();
let entity = world.spawn_entity();

let mut commands = Commands::new();
commands.attach_component(&entity, Health(100));
commands.flush(&mut world).unwrap();

assert!(world.get_component_store::<Health>().is_some());
```

`Commands` mirrors `spawn`, `attach_component`, `attach_bundle`, `insert_resource`,
and `remove_component`. Order is preserved within one command buffer.

## Intervals

A system can run less often than the frame rate:

```rust
use std::time::Duration;
use ignit::ecs::Schedule;
use ignit::ecs_bridge::Position;

fn my_system(_position: &Position) {}

let mut schedule = Schedule::new();
schedule.add_system_with_interval(my_system, Duration::from_millis(250));
```

`Schedule::add_low_priority_system` is the one-second shorthand. The first tick
always runs; missed ticks are dropped rather than replayed. `Schedule::run`
ignores intervals, while the runtime passes the frame time so they apply.

## Frame order

Each update:

1. tick timers,
2. process overlay events and poll gamepads,
3. run the core schedule (time, frame counter, input snapshot),
4. run the UI phase (`UiSchedule`, with `&mut World`),
5. process deferred touch/wheel input and apply UI capture,
6. mask focused-text keyboard input,
7. snapshot input,
8. poll the glTF importer,
9. run the game schedule with `TotalTime`,
10. process engine events and flush commands.

Each redraw: apply the UI's dock viewport and camera aspect, realize cameras,
lights, environment, and models, cull, build bind groups and scene data, then
the shadow pass, skybox, models, main-encoder overlays, UI, and owned overlays.

The practical consequence: gameplay systems see a stable input snapshot for the
whole frame, and UI systems run before gameplay so they can consume input first.
