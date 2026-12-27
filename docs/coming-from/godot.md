# Coming from Godot

Godot scenes are trees of `Node`s with scripts and signals. Ignit has no node
tree: an entity is an identity, components are data, systems run behaviour, and
resources hold app-wide state. Signals map to typed event queues; scene
composition maps to spawning entities with components.

## Concept map

| Godot | Ignit | Read |
|---|---|---|
| `Node` / node type | [`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html) with components; no node class or inheritance | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Script attached to a node | Data components plus systems | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| `_process(delta)` | System in the game schedule; `DeltaTime` is a resource | [Write a system](../cookbook/systems.md) |
| `_physics_process(delta)` | Physics module step; gameplay writes movement intent | [Add physics to an object](../cookbook/add-physics.md) |
| `signal` / `connect` | [`Events<T>`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html) queue and reader systems | [Send and consume events](../cookbook/events.md) |
| Autoload / singleton | Resource or module | [Use a resource](../cookbook/resources.md), [Writing a module](../extending/writing-a-module.md) |
| `Resource` configuration data | Resource or engine descriptor | [Descriptors and realization](../concepts/descriptors.md) |
| `instantiate()` / `queue_free()` | `spawn_bundle` / `despawn_entity`; [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html) from systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| Groups | Marker components and `With`/`Without` query filters | [Query components](../cookbook/query-components.md) |
| `get_node` / `NodePath` | No path lookup; store an `Entity` handle or query components | [Keep track of an entity](../cookbook/entity-handles.md) |
| Node transform | [`Transform2D`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Transform2D.html) in 2D; 3D gameplay uses [`Position`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Position.html) and [`Rotation`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Rotation.html) | [Descriptors and realization](../concepts/descriptors.md) |
| UI control callbacks | Read `UiEvent` / `UiAction` in a system | [UI overview](../ui/index.html) |

## A spinning `Node2D`

In Godot a node owns its script and updates its own rotation:

```gdscript
extends Node2D

const SPEED := 90.0

func _process(delta):
    rotation_degrees += SPEED * delta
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

Register the module with `add_module(Game)`. There is no node script or
per-node callback: `Spin` is data, `SpinSystem` is selected by the components it
asks for, and the entity is only identity.

## What else changes

There is no scene tree, node path, or per-node lifecycle. A `_ready` equivalent
is module setup; a `_process` equivalent is a system. Signals split into state
and notifications: use a component or resource for “this is currently true” and
an `Events<T>` queue for “this just happened”. User-owned queues must be cleared
after readers or consumed with `drain`; physics, UI, and audio own and republish
their queues. See [Send and consume events](../cookbook/events.md) for ownership.

Groups and node-type checks become components and query filters. Finding a node
becomes holding its `Entity` handle or querying the component that identifies
it. Instancing a packed scene becomes a spawn function or component bundle.
Procedural scene documents and UI documents cover data-driven authoring where a
scene file is useful, but there is no hidden runtime node tree behind them.

Physics ownership differs too. Dynamic bodies own their simulated pose; use
velocity, teleport requests, or a character controller as intent. A visible 3D
model is moved through the engine's model components, not by assuming that
attaching `Position` alone moves what is rendered, and `Parent`/`Children` do
not propagate transforms.
