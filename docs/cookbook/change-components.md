# Change or remove components

Components are values stored by type. Setting a new value replaces the old one;
there is no stack of values for the same type. These immediate operations use
`&mut World` and belong in setup or setup helpers.

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct Frozen;

#[derive(Debug)]
struct Speed(f32);

struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        let enemy = ecs.spawn_bundle((Enemy, Health(50)));

        // Replace one existing component type.
        ecs.attach_component(&enemy, Health(25))
            .expect("the entity is still alive");

        // Add new types and replace existing ones in one call.
        ecs.attach_bundle(&enemy, (Health(10), Frozen, Speed(0.0)))
            .expect("the entity is still alive");

        // Remove a component by type.
        ecs.detach_component::<Frozen>(&enemy)
            .expect("the Frozen store exists and the entity is alive");

        vec![]
    }
}
```

After this setup the entity has `Enemy`, `Health(10)`, and `Speed(0.0)`. `Frozen`
is gone. Attaching a component does not spawn a second component of the same
type; it replaces the existing value. Attaching a bundle keeps components that
were not in the tuple.

`attach_component` returns an error if the entity handle is stale.
`detach_component` returns an error for a stale entity or when no store for that
component type has ever been created. If the store exists but the entity does
not have the component, there is nothing to remove and the call succeeds. Use
`world.is_valid(&entity)` when a handle may be stale.

Removing a component removes that capability: without `Frozen`, the entity no
longer matches a `With<Frozen>` query. Removing `Health` does not despawn the
entity; it only removes the value.

## Changing values over time

A running system should change values as part of its update:

- a function system can take `&mut Health` for component-wise work;
- a query can take `Write<Health>` for filtered or multi-component updates;
- a targeted change to one entity can use `Commands::attach_component`, which
  replaces the component at the end of the schedule.

Do not call setup helpers from a system; systems receive a shared `&World`. See
[Change the world from a system](commands.md) and
[Query components](query-components.md).

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
