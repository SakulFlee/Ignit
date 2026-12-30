# Entities, components, and resources

An entity is only an identity. Everything it is, has, or can do comes from
components attached to it. Resources hold data that does not belong to one
entity.

## Entities are identities, not objects

[`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html) is a
small, copyable, generational handle. It has an `index` and a `generation`.
Spawning allocates a slot. Despawning removes the entity's components and
bumps the generation, so an old handle cannot refer to whatever is spawned into
that slot later.

```rust
# extern crate ignit;
use ignit::ecs::World;

let mut world = World::new();
let first = world.spawn_entity();
world.despawn_entity(&first);

let second = world.spawn_entity();
assert_ne!(first, second);
assert!(!world.is_valid(&first));
```

An entity by itself is valid and has no components. Use `world.is_valid(&entity)`
before acting on a handle that may have outlived its entity. Logical handles
are easy to copy into components or system state; copying one does not keep the
entity alive.

## Components are plain data

A component is any value that implements `Debug + Send + Sync`. The trait is
blanket-implemented, so there is no derive or registration step:

```rust
#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Inventory {
    slots: Vec<Option<String>>,
}
```

Components can be zero-sized markers such as `Player` or `Frozen`. Performance
comes from storing each component type in its own sparse set; systems and
queries then work over the types they need instead of walking an object graph.

Prefer small, focused components over one large “entity data” component. A
`Position` used by movement and a `Health` used by combat should be independent
values.

## Spawning and bundles

`spawn_bundle` creates an entity and attaches a tuple of components in one call:

```rust
# extern crate ignit;
use ignit::cgmath::Point3;
use ignit::ecs::World;
use ignit::ecs_bridge::{Position, Rotation};

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Player;

let mut world = World::new();
let player = world.spawn_bundle((
    Position(Point3::new(0.0, 1.0, 0.0)),
    Rotation::identity(),
    Health(100),
    Player,
));
```

The tuple is a bundle. A single-component bundle needs a trailing comma:
`world.spawn_bundle((Player,))`. Bundles also work with
`attach_bundle(&entity, (...))`.

`attach_component(&entity, value)` attaches one value. Attaching a component
type that the entity already has **replaces** it; components are values, not
stacks of named properties. `detach_component::<C>(&entity)` removes a type.
These immediate methods require `&mut World`, so they are normally used in
setup or in helper functions called from setup.

Inside a running system, structural changes go through
[`Commands`](commands-events.md). The same add, replace, remove, and spawn
operations are queued and applied after the schedule.

## Resources are world-wide values

A resource is one value of a type, owned by the world:

```rust
# extern crate ignit;
use ignit::ecs::World;

#[derive(Debug)]
struct Score(u32);

#[derive(Debug, Default)]
struct GameSettings {
    difficulty: f32,
}

let mut ecs = World::new();
ecs.insert_resource(Score(0));
ecs.insert_resource(GameSettings::default());
```

Resources suit global configuration, counters, caches, and subsystem owners.
The engine uses them for things such as `ActiveCamera`, `RenderSettings`, and
the physics world. They are not attached to an entity and they do not need to
be `Debug`; inserting requires `Send + Sync`.

The distinction is practical:

- If every entity of a kind can have its own value, it is probably a
  component. Health, velocity, and a spin speed are components even if only the
  player currently has them.
- If exactly one value exists for the whole app, it is probably a resource.
  High score, selected camera, and simulation settings are resources.

To read or write a resource, use `world.get_resource::<T>()` or
`world.get_resource_mut::<T>()`. Those return `Option` because the resource may
not have been inserted. Systems can also take `Res<T>` or `ResMut<T>` as
function parameters; see [Systems and queries](systems-and-queries.md).

## Hierarchy is data; the engine propagates transforms

The ECS crate provides [`Parent` and `Children`](https://docs.rs/ignit/latest/ignit/ecs/hierarchy/index.html)
components and helpers to maintain a structural parent/child relationship.
The components themselves are pure data: despawning a parent does not despawn
its children, and a bare `Parent` component does not compute transforms on its
own.

When an entity needs to follow another, add
[`LocalTransform`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.LocalTransform.html)
to the hierarchy nodes. The runtime's transform pass resolves `Parent` links
into [`GlobalTransform`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.GlobalTransform.html)
and writes the world pose back to [`Position`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Position.html)
and [`Rotation`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Rotation.html)
for cameras, lights, renderers, and other consumers. Runtime links such as a
held object or a rider use [`Slots`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Slots.html)
and [`Attachment`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Attachment.html)
instead of changing the scene parent. See the
[Transform hierarchy and attachments](../../cookbook/transform-hierarchy.md)
recipe for both patterns.

## API reference

- [`World`](https://docs.rs/ignit/latest/ignit/ecs/struct.World.html)
- [`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html)
- [`Bundle`](https://docs.rs/ignit/latest/ignit/ecs/trait.Bundle.html)
- [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html)

For the corresponding tasks, start with the
[Cookbook](../../cookbook/index.html).
