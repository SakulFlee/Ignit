# Spawn an entity with components

Create an entity that carries several pieces of data in one operation. This is
the normal way to build initial objects in a module's `setup`.

## In setup

`setup` receives `&mut World`. A tuple of components is a bundle:

```rust
#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Speed(f32);

#[derive(Debug)]
struct Enemy;

let enemy = ecs.spawn_bundle((
    Enemy,
    Health(75),
    Speed(3.5),
));
```

`spawn_bundle` returns the new [`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html).
Keep it if a system will target that specific entity later. The entity has
exactly the components in the tuple; there is no class definition, prefab
type, or required component list to update.

A bundle can contain up to twelve components. One component needs a trailing
comma so Rust parses a tuple:

```rust
let marker_only = ecs.spawn_bundle((Enemy,));
```

To create an identity first, use `spawn_entity` and attach afterward:

```rust
let entity = ecs.spawn_entity();
ecs.attach_component(&entity, Enemy).expect("fresh entity");
ecs.attach_component(&entity, Health(75)).expect("fresh entity");
```

Attaching to a fresh entity cannot fail. `attach_component` returns a `Result`
because it also rejects stale handles.

## From a running system

A system cannot take `&mut World`. Queue the spawn through `Commands`:

```rust
use ignit::ecs::Commands;

fn spawn_wave(commands: &mut Commands) {
    let enemy = commands.spawn_bundle((Enemy, Health(75), Speed(3.5)));
    commands.attach_component(&enemy, SpawnedThisFrame);
}

#[derive(Debug)]
struct SpawnedThisFrame;
```

The entity exists after the schedule flushes commands, not when
`spawn_bundle` returns. The returned handle is a placeholder for further
commands in the same buffer. Do not store it for a later frame. See
[Change the world from a system](commands.md) for the full deferred pattern.

## Make it visible

An entity carrying gameplay components is not automatically rendered. A 2D
object needs the components the 2D scene extracts:

```rust
use ignit::cgmath::Vector2;
use ignit::ecs_bridge::{Shape2D, Transform2D};

let visual = ecs.spawn_bundle((
    Transform2D::from_translation(Vector2::new(0.0, 2.0)),
    Shape2D::circle(0.5, [0.9, 0.4, 0.2, 1.0]),
));
```

Register `Scene2DModule` so those components are drawn. A 3D object needs a
`ModelDescriptor`, `ModelInstances`, and `ModelDirty(true)`; the
[first app](../getting-started/first-app.md) shows a complete scene and
[Descriptors and realization](../concepts/descriptors.md) explains the split.

A single entity can carry both gameplay and visual components:

```rust
let crate_entity = ecs.spawn_bundle((
    Health(20),
    Transform2D::from_translation(Vector2::new(0.0, 4.0)),
    Shape2D::quad(Vector2::new(0.8, 0.8), [0.6, 0.5, 0.3, 1.0]),
));
```

For a 3D render that also moves under simulation, attach the physics
components to the model entity; see
[Add physics to an object](add-physics.md).

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Change or remove components](change-components.md)
- [Write a module](../extending/writing-a-module.md)
