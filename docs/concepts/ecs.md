# The ECS is the engine

Ignit does not have a scene graph or a separate "engine object" hierarchy. The
engine is built on its entity-component-system (ECS), and almost everything you
interact with — a camera, a mesh, a light, a physics body, a UI node, a system
that animates them — is ordinary ECS data or an ordinary ECS system.

Understanding this one idea makes the rest of the API much easier to predict.

## The pieces

| Piece | What it is in Ignit |
|-------|---------------------|
| **World** | Owns entities, component stores, resources, and the schedule that runs systems. Your module receives `&mut World` in `setup`. |
| **Entity** | A generational handle. It has no type or behaviour of its own; it is just an identity that components attach to. |
| **Component** | Plain data attached to an entity. Any `Debug + Send + Sync` type qualifies. `Position`, `ModelDescriptor`, `RigidBody3D`, and `UiNode` are all components. |
| **Resource** | Singleton data owned by the world, such as `ActiveCamera`, `RenderSettings`, `InputSnapshot`, or a physics world. |
| **System** | A function or struct that reads and writes components, resources, and events. Systems are grouped into schedules and run every frame. |
| **Events** | Per-frame typed queues (`Events<T>`) for facts like a collision starting or an audio clip being requested. |

```mermaid
flowchart LR
    World["World"] --> Entities["Entities<br/>generation-checked handles"]
    World --> Components["Component stores<br/>sparse sets by type"]
    World --> Resources["Resources<br/>one instance per type"]
    World --> Schedule["Schedule<br/>ordered, conflict-batched systems"]
    Schedule --> Systems["Systems<br/>read/write components + resources"]
    Systems -->|"Commands: deferred spawn/attach/despawn"| World
```

## Composition instead of inheritance

There is no `Player` base class. A player is an entity with whatever components
it needs: a `Position`, a `ModelInstances`, a `CharacterController3D`, an
`AudioSource`, and so on. Removing a component removes a capability. A bundle
is just a tuple of components attached in one call:

```rust
let entity = world.spawn_bundle((
    Position(Point3::new(0.0, 1.0, 0.0)),
    RigidBody3D::dynamic(),
    Collider3D::new(ColliderShape3D::ball(0.5)),
));
```

Components are added, replaced, or removed with `attach_component`,
`attach_bundle`, and `remove_component`. Queries filter entities by what they
have or lack, for example `Query<(Read<Position>, Write<Velocity>), With<Player>>`.

## Why the engine itself lives here

Camera, model, light, and environment data are components and resources too.
The renderer does not reach into gameplay objects; it reads ECS state and
realizes it. Physics, audio, animation, UI, and the editor are systems over the
same world.

That has a few practical consequences:

- **Engine features are modules that insert resources and return systems.** You
  register `PhysicsModule3D` or `AudioModule` the same way you register your own
  gameplay module.
- **You can add your own components and systems.** The engine has no privileged
  "gameplay layer"; your systems run in the same game schedule as engine
  systems.
- **Systems declare what they touch.** The ECS derives a `ComponentAccess` set
  and batches systems that do not conflict, so independent systems can run in
  parallel. Systems that mutate the same component type run in order.
- **Structural changes are deferred.** Systems run with shared `&World` access;
  spawning, attaching, and despawning go through `Commands` and flush after the
  schedule. Resource changes and event sends act immediately as data, with
  their own access rules.
- **Everything is inspectable.** The debug UI's ECS panel and your own systems
  see the same data; there is no hidden state beside the world.

## A small system

```rust
use ignit::ecs::{Schedule, World};
use ignit::ecs_bridge::Position;

#[derive(Debug, Clone, Copy)]
struct Bob(f32);

fn bob(position: &mut Position, bob: &Bob) {
    position.0.y += bob.0.sin() * 0.01;
}

let mut world = World::new();
let entity = world.spawn_bundle((Position(Point3::ZERO), Bob(0.0)));
let mut schedule = Schedule::new();
schedule.add_system(bob);
schedule.run(&mut world);
```

This is the whole programming model. Most Ignit code is exactly this: data on
entities, plus systems that update it.

## Where the rest of the engine fits

- **Descriptors** are just components and resources that describe what you
  want; see [Descriptors and realization](descriptors.md).
- **Modules** organize systems and state into reusable plugins; see
  [Schedules and the frame](schedules.md) and
  [Writing a module](../extending/writing-a-module.md).
- **Replaceable backends** read and write these same ECS types at their
  boundary; see [Core, modules, and replaceable backends](architecture.md).

## API reference

The `ignit_ecs` crate documents the types and traits in detail:
[`World`](https://docs.rs/ignit/latest/ignit/ecs/struct.World.html),
[`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html),
[`Schedule`](https://docs.rs/ignit/latest/ignit/ecs/struct.Schedule.html), and
[`Query`](https://docs.rs/ignit/latest/ignit/ecs/struct.Query.html).
