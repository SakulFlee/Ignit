# Keep track of an entity and despawn it safely

An `Entity` is a copyable handle with a generation. Store it when a system
needs to target one specific entity, and treat it as invalid once despawned.

## Create and store the handle in setup

The usual pattern is to spawn a long-lived entity during module setup and pass
its handle into the systems that need it:

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{Commands, ComponentAccess, Entity, System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug, Clone, Copy)]
struct Health(u32);

#[derive(Debug)]
struct Player;

struct Game {
    player: Entity,
}

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        let player = ecs.spawn_bundle((Player, Health(100)));
        vec![Box::new(DespawnOnZero {
            player,
            access: ComponentAccess::new().writes::<Health>(),
        })]
    }
}

struct DespawnOnZero {
    player: Entity,
    access: ComponentAccess,
}

impl System for DespawnOnZero {
    fn name(&self) -> &str {
        "despawn_on_zero"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        if !world.is_valid(&self.player) {
            return;
        }

        let health = world
            .get_component_store::<Health>()
            .and_then(|store| store.get_component(self.player.index).copied());

        if health.is_some_and(|health| health.0 == 0) {
            commands.despawn_entity(&self.player);
        }
    }
}
```

`world.is_valid` checks both the slot and its generation, so a reused index
does not make a stale handle valid. Despawning happens at the next command
flush. On the following frame `is_valid` is false and the system returns.

If the system never needs the entity again, replace the stored handle with a
new one when respawning it. If it may see the entity disappear from elsewhere,
keep the validity check at the top of `run`.

## Read one entity's component

A query iterates matching component data without returning the entity. For a
known handle, read its component store by the handle's `index`:

```rust
# extern crate ignit;
use ignit::ecs::{Entity, World};

#[derive(Debug, Clone, Copy)]
struct Health(u32);

fn health_of(world: &World, entity: Entity) -> Option<u32> {
    if !world.is_valid(&entity) {
        return None;
    }
    world
        .get_component_store::<Health>()
        .and_then(|store| store.get_component(entity.index).map(|health| health.0))
}
```

The handle's generation was checked with `world.is_valid` first. The store may
be absent if no entity has ever had that component type.

To change one entity's component, either queue a replacement through
`Commands::attach_component` or mutate a write store in a declared write
system. For value changes across many matching entities, use a query; see
[Query components](query-components.md).

## Find an entity created at runtime

Commands do not return a real handle after the flush. If another system only
needs to find an entity created at runtime, use a marker and scan live handles:

```rust
# extern crate ignit;
use ignit::ecs::{Entity, World};

#[derive(Debug)]
struct Player;

fn find_player(world: &World) -> Option<Entity> {
    for entity in world.entities() {
        let is_player = world
            .get_component_store::<Player>()
            .is_some_and(|store| store.get_component(entity.index).is_some());
        if is_player {
            return Some(entity);
        }
    }
    None
}
```

Scanning every live entity is reasonable for a few named objects. For
frequently targeted entities, create them in setup and store the handle in the
system or a resource. For many entities, prefer a query over marker filtering
and update all matches together.

## Despawn and cleanup rules

- Despawning removes every component on the entity and invalidates the handle.
- Removing a component does not despawn the entity.
- Despawning an entity does not remove handles that refer to it; validate
  before use.
- `Parent` and `Children` are data. Despawning a parent does not recursively
  despawn its children. The transform pass cleans stale parent links and
  attachments whose target entity disappeared, but ownership cleanup remains
  yours.

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Change the world from a system](commands.md)
- [Patterns and pitfalls](../concepts/ecs/patterns.md)
