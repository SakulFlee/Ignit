# Coming from Bevy

Bevy and Ignit are both ECS-first Rust engines: apps compose plugins, plugins
add resources and systems, systems query components, and `Commands` defers
structural changes. Ignit's ECS is smaller and has its own registration style
and several deliberate limits.

## Concept map

| Bevy | Ignit | Read |
|---|---|---|
| `App` | [`App`](https://docs.rs/ignit/latest/ignit/app/struct.App.html) | [Schedules and the frame](../concepts/schedules.md) |
| `Plugin` | [`Module`](https://docs.rs/ignit/latest/ignit/app/trait.Module.html); `setup` builds state and returns systems | [Writing a module](../extending/writing-a-module.md) |
| `#[derive(Component)]` | Plain data type; any `Debug + Send + Sync` value is a component | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `Bundle` derive | Tuple of components, up to twelve; no required components | [Spawn an entity](../cookbook/spawn-an-entity.md) |
| `add_systems(Update, ...)` | Return systems from a module | [Write a system](../cookbook/systems.md) |
| `Startup` schedule | `Module::setup` with `&mut` [`World`](https://docs.rs/ignit/latest/ignit/ecs/struct.World.html) | [Schedules and the frame](../concepts/schedules.md) |
| `Query<...>` system parameter | [`Query`](https://docs.rs/ignit/latest/ignit/ecs/struct.Query.html) inside a custom [`System`](https://docs.rs/ignit/latest/ignit/ecs/trait.System.html), not a function parameter | [Query components](../cookbook/query-components.md) |
| `Res<T>` / `ResMut<T>` | Same resource wrappers, supported by function systems | [Use a resource](../cookbook/resources.md) |
| `Local<T>` | Field on the custom `System` struct | [Write a system](../cookbook/systems.md) |
| `Commands` | [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html), flushed after the schedule | [Change the world from a system](../cookbook/commands.md) |
| `EventReader` / `EventWriter` | [`Events<T>`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html): read, send, and clear or drain yourself | [Send and consume events](../cookbook/events.md) |
| `Time` | `DeltaTime` and `TotalTime` resources | [Schedules and the frame](../concepts/schedules.md) |
| Asset handles / `AssetServer` | Descriptors and file-backed asset loading | [Assets and the content pipeline](../concepts/assets.md) |

## A spinning entity

The Bevy version uses a derived component and a system parameter query:

```rust,ignore
#[derive(Component)]
struct Spin(f32);

fn spin(time: Res<Time>, mut query: Query<(&mut Transform, &Spin)>) {
    for (mut transform, spin) in &mut query {
        transform.rotate_y(spin.0 * time.delta_secs());
    }
}

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_systems(Update, spin)
        .run();
}
```

In Ignit the same thing is built from three separate pieces. Register
`Scene2DModule` before `Game` so the shape is drawn.

### Component definition

A component is plain data. It does not own behaviour.

```rust
# extern crate ignit;
// `Spin` is a component: any `Debug + Send + Sync` value qualifies.
#[derive(Debug)]
struct Spin(f32);
```

### Entity definition

The engine already provides `Transform2D` and `Shape2D`. An entity has no class;
its definition is the component bundle it is spawned with.

```rust
# extern crate ignit;
# use ignit::cgmath::Vector2;
# use ignit::ecs::{Entity, World};
# use ignit::ecs_bridge::{Shape2D, Transform2D};
# #[derive(Debug)]
# struct Spin(f32);
// Spawn an entity with a 2D shape, transform, and spin value.
fn spawn_spinner(ecs: &mut World) -> Entity {
    ecs.spawn_bundle((
        Transform2D::from_translation(Vector2::new(0.0, 0.0)),
        Shape2D::quad(Vector2::new(0.6, 0.6), [0.9, 0.4, 0.2, 1.0]),
        Spin(90.0_f32.to_radians()),
    ))
}
```

### Module definition

The module creates the entity in `setup` and returns the system that updates
matching entities every tick.

```rust
# extern crate ignit;
# use ignit::app::Module;
# use ignit::cgmath::Vector2;
# use ignit::ecs::{
#     Commands, ComponentAccess, Entity, Query, Read, System, World, Write,
# };
# use ignit::ecs_bridge::{DeltaTime, Shape2D, Transform2D};
# use ignit::wgpu::{Device, Queue};
# #[derive(Debug)]
# struct Spin(f32);
# fn spawn_spinner(ecs: &mut World) -> Entity {
#     ecs.spawn_bundle((
#         Transform2D::from_translation(Vector2::new(0.0, 0.0)),
#         Shape2D::quad(Vector2::new(0.6, 0.6), [0.9, 0.4, 0.2, 1.0]),
#         Spin(90.0_f32.to_radians()),
#     ))
# }
struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        spawn_spinner(ecs);
        vec![Box::new(SpinSystem::new())]
    }
}

// A system is not attached to one object. It declares the data it touches and
// runs for every matching entity.
struct SpinSystem {
    access: ComponentAccess,
}

impl SpinSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<Spin>()
                .writes::<Transform2D>(),
        }
    }
}

impl System for SpinSystem {
    fn name(&self) -> &str {
        "spin"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let delta = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |time| time.0 as f32);
        let mut query: Query<(Write<Transform2D>, Read<Spin>)> =
            Query::new(world);
        for (transform, spin) in query.iter() {
            transform.rotation += spin.0 * delta;
        }
    }
}
```

Register the module with `add_module(Game)`. There is no system-function
inference for `Query` or `Local`: a custom `System` owns state and declares its
`ComponentAccess`. It receives `&World` and `&mut Commands`, so direct value
writes are immediate and structural changes happen at flush.

## Registration and queries

There is no builder where each system names its schedule and ordering group.
A module's `setup` returns the systems for the shared game schedule; the runtime
merges modules in registration order. Function systems work for component-wise
updates and resource-only work, but cannot run a filtered query. Their query
access is narrower than Bevy's parameter inference.

Ignit queries support `Read<T>`, `Write<T>`, `With<T>`, `Without<T>`, and
tuples of filters. They do not yield `Entity`, and there is no `Option<&T>`
matching or change detection (`Changed<T>` / `Added<T>`). To target a known
entity, store its handle and use its component store or queue changes through
`Commands`; to track changes, keep the previous value or attach a dirty marker.
Entity handles created inside a command buffer are placeholders until flush and
cannot be saved as real handles for later frames.

Events are resources containing a queue. Unlike Bevy's automatically rotated
event readers, a user-owned queue must be cleared after all readers or drained
by a single consumer. Physics, UI, and audio own and republish their event
queues.

## Features without an Ignit equivalent today

The current ECS does not provide observers or hooks, states and state-transition
schedules, relations with components on both sides, required components,
change detection, derive macros for components or bundles, or reflection and a
general reflected ECS scene format. Use plain components, resources, marker
flags, explicit cleanup systems, and events for these patterns.

Physical parent/child data exists as `Parent` and `Children`, but it is not a
generic relation system and does not propagate transforms or clean up
automatically. Physics and rendering have explicit ownership rules: dynamic
bodies own their poses, and visible 3D models are moved through the engine's
model components rather than by relying on gameplay transform components alone.
