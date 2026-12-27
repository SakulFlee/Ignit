# Spawn an entity with components

Create an entity that carries several pieces of data in one operation. This is
the normal way to build initial objects in a module's `setup`.

## In setup

`setup` receives `&mut World`. A tuple of components is a bundle:

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Speed(f32);

#[derive(Debug)]
struct Enemy;

struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        let enemy = ecs.spawn_bundle((Enemy, Health(75), Speed(3.5)));

        // A one-component bundle needs a trailing comma.
        let marker_only = ecs.spawn_bundle((Enemy,));

        // Or create the identity first and attach values to it.
        let other = ecs.spawn_entity();
        ecs.attach_component(&other, Enemy).expect("fresh entity");
        ecs.attach_component(&other, Health(50)).expect("fresh entity");

        let _ = (enemy, marker_only, other);
        vec![]
    }
}
```

`spawn_bundle` returns the new
[`Entity`](https://docs.rs/ignit/latest/ignit/ecs/struct.Entity.html). Keep it
if a system will target that specific entity later. The entity has exactly the
components in the tuple; there is no class definition, prefab type, or required
component list to update. A bundle can hold up to twelve components.

## From a running system

A system cannot take `&mut World`. Queue the spawn through
[`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html):

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{Commands, IntoSystem, System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct SpawnedThisFrame;

fn spawn_enemy(commands: &mut Commands) {
    let enemy = commands.spawn_bundle((Enemy, Health(75)));
    commands.attach_component(&enemy, SpawnedThisFrame);
}

struct Game;

impl Module for Game {
    fn setup(
        &self,
        _ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        let spawn: Box<dyn System> = spawn_enemy.into_system();
        vec![spawn]
    }
}
```

The entity exists after the schedule flushes commands, not when
`spawn_bundle` returns. The returned handle is a placeholder for further
commands in the same buffer. Do not store it for a later frame. See
[Change the world from a system](commands.md) for the deferred pattern.

## Make it visible

An entity carrying gameplay components is not automatically rendered. A 2D
object needs components that the 2D scene extracts. Add `Shape2D` and
`Transform2D`, and register `Scene2DModule` in the app:

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::cgmath::Vector2;
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{Shape2D, Transform2D};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Health(u32);

struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        ecs.spawn_bundle((
            Health(20),
            Transform2D::from_translation(Vector2::new(0.0, 4.0)),
            Shape2D::quad(Vector2::new(0.8, 0.8), [0.6, 0.5, 0.3, 1.0]),
        ));
        vec![]
    }
}
```

For a 3D scene, use the model setup shown in the
[first app](../getting-started/first-app.md): the engine's model components and
procedural scene helpers create the rendered scene from entity data. For a
physics body, see [Add physics to an object](add-physics.md).

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Change or remove components](change-components.md)
- [Write a module](../extending/writing-a-module.md)
