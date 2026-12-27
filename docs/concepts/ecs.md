# The ECS is the engine

Ignit has no scene graph and no privileged “engine object” hierarchy. The
engine is built on an entity-component-system (ECS): a camera, a mesh, a
physics body, a UI node, and the system that moves them are all ordinary ECS
data and ordinary ECS systems.

That one idea explains most of the API. When you want something to happen, ask
two questions: **what data does it need**, and **which system updates that
data**?

## The pieces

| Piece | What it is in Ignit |
|-------|---------------------|
| **World** | Owns entities, component stores, resources, and events. Your module receives `&mut World` during setup. |
| **Entity** | A generational identity. It has no type or behaviour of its own; components attach to it. |
| **Component** | Plain data attached to an entity. Any `Debug + Send + Sync` type qualifies, with no derive required. |
| **Resource** | One value of a type owned by the world, such as game settings or a physics world. |
| **System** | Code that reads and writes components, resources, and events during the game schedule. |
| **Event** | A typed value in a per-frame queue, used for facts such as a collision or a button press. |

```mermaid
flowchart LR
    World["World"] --> Entities["Entities<br/>generation-checked handles"]
    World --> Components["Component stores<br/>sparse sets by type"]
    World --> Resources["Resources<br/>one instance per type"]
    World --> Events["Events<br/>per-frame queues"]
    Schedule["Schedule"] --> Systems["Systems"]
    Systems -->|"read / write data"| Components
    Systems -->|"read / write singletons"| Resources
    Systems -->|"read / write messages"| Events
    Systems -->|"deferred structural changes"| Commands["Commands"]
    Commands -->|"applied after the schedule"| World
```

## Data first

Suppose a player has health and a regeneration rate. There is no `Player` base
class to inherit from. There is an entity with plain component values:

```rust
# extern crate ignit;
use ignit::ecs::World;

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

#[derive(Debug)]
struct Player;

let mut world = World::new();
let player = world.spawn_bundle((
    Health(100),
    Regen(2.0),
    Player,
));
```

`Player` is a zero-sized marker component. It turns “an entity that has health
and regeneration” into “the entity we consider the player”. Systems can then
select entities with or without particular components.

A bundle is just a tuple of components attached together. It is a convenience
for composition, not an object definition: you can add, replace, or remove any
component later.

## Behaviour lives in systems

A system does the work. A simple function system operates on component values:

```rust
# extern crate ignit;
#[derive(Debug, Clone)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

fn regenerate(health: &mut Health, regen: &Regen) {
    health.0 = health.0.saturating_add(regen.0 as u32);
}
```

The ECS calls it for entities that have both components. For work that needs a
specific entity, a stored resource, a query, or deferred changes, implement
the [`System`](https://docs.rs/ignit/latest/ignit/ecs/trait.System.html) trait.
Systems declare what they access; the schedule orders conflicting systems and
can run independent ones in parallel.

Normally you never run a schedule by hand. A [`Module`](schedules.md) returns
its systems from `setup`, and the runtime merges every module's systems into
the game schedule.

## Engine features use the same world

Camera, model, light, and environment data are components and resources too.
The renderer does not reach into gameplay objects; it reads ECS state and
realizes it. Physics, audio, animation, UI, and the editor work the same way.

The practical consequences are:

- **Engine features are modules.** Register `PhysicsModule3D` or
  `AudioModule` the same way you register your own module.
- **Gameplay has no separate layer.** Your components and systems sit in the
  same world and schedule as engine systems.
- **Data and engine state stay separate.** Descriptors describe what you want;
  realization turns them into GPU resources. A physics body's pose is written
  by physics; gameplay writes movement intent.
- **Structural changes are deliberate.** Setup can change the world
  immediately. Systems run with shared world access and queue spawns, attaches,
  and despawns through `Commands`.
- **Everything is inspectable.** The debug UI's ECS panel and your systems see
  the same data.

## Where to go next

- [Entities, components, and resources](ecs/entities-components-resources.md)
  explains the data model and how to shape components.
- [Systems and queries](ecs/systems-and-queries.md) explains the two ways to
  write systems, queries, and access declarations.
- [Commands, events, and frame boundaries](ecs/commands-events.md) explains
  what changes immediately, what waits until the schedule ends, and how systems
  communicate.
- [Patterns and pitfalls](ecs/patterns.md) covers common designs and the
  engine-specific rules that are easy to miss.
- The [Cookbook](../cookbook/index.html) has complete patterns for specific
  goals, such as spawning an entity, querying components, or adding physics.

For the API types, see the [`ignit_ecs`](https://docs.rs/ignit/latest/ignit/ecs/index.html)
reference.
