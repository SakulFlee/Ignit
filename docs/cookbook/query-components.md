# Query components

A query iterates the entities that match a set of component data and filters.
It is the usual way to update many matching entities at once in a custom
`System`.

## Query data and filters

```rust
# extern crate ignit;
use ignit::ecs::{
    Commands, ComponentAccess, Query, Read, System, With, Without, World, Write,
};

#[derive(Debug, Clone, Copy)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

#[derive(Debug)]
struct Player;

#[derive(Debug)]
struct Dead;

struct RegeneratePlayers {
    access: ComponentAccess,
}

impl RegeneratePlayers {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<Health>()
                .reads::<Regen>()
                .reads::<Player>()
                .reads::<Dead>(),
        }
    }
}

impl System for RegeneratePlayers {
    fn name(&self) -> &str {
        "regenerate_players"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let mut query: Query<
            (Write<Health>, Read<Regen>),
            (With<Player>, Without<Dead>),
        > = Query::new(world);

        for (health, regen) in query.iter() {
            health.0 = health.0.saturating_add(regen.0 as u32);
        }
    }
}
```

The data tuple requests the components needed for the update. An entity must
have every type in the data tuple. `With<T>` requires another component without
reading its value; `Without<T>` excludes entities that have it. Filters combine
as a tuple.

`Read<T>` and `Write<T>` are markers around the component type, not the values
themselves. The iterator yields `(health, regen)` where `health` is `&mut
Health` and `regen` is `&Regen`. Iteration order follows the component stores,
so do not assume sorted entity order.

Declare every component the query reads or writes. The access set is what
prevents another system that reads or writes the same component from running
in the same batch.

## Change one specific entity

Queries do not return entity handles. If the system already has an entity
handle, use its component store:

```rust
# extern crate ignit;
use ignit::ecs::{Commands, ComponentAccess, Entity, System, World};

#[derive(Debug, Clone, Copy)]
struct Health(u32);

struct HealPlayer {
    player: Entity,
    access: ComponentAccess,
}

impl HealPlayer {
    fn new(player: Entity) -> Self {
        Self {
            player,
            access: ComponentAccess::new().writes::<Health>(),
        }
    }
}

impl System for HealPlayer {
    fn name(&self) -> &str {
        "heal_player"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        if !world.is_valid(&self.player) {
            return;
        }

        let current = world
            .get_component_store::<Health>()
            .and_then(|store| store.get_component(self.player.index).copied());

        if let Some(Health(amount)) = current {
            commands.attach_component(
                &self.player,
                Health(amount.saturating_add(10)),
            );
        }
    }
}
```

The replacement is queued through `Commands` because the store access is
immutable. To mutate one entity directly instead, take a write store and
declare the write access. Queries and store writes are immediate value changes;
only structural changes are deferred.

See [Keep track of an entity](entity-handles.md) for creating and storing
`player`.

## Limits of the query API

The current ECS query model is deliberately small:

- **No entity handle in the item.** The iterator yields component data only.
  Target known entities through stored handles or a component store.
- **No optional components.** An entity matches only when it has all requested
  data components.
- **No change detection.** There are no `Changed` or `Added` filters. Store the
  previous value in the system or attach a dirty marker when a value changes.
- **No query-driven structural changes.** Adding, removing, spawning, and
  despawning still go through `Commands`, after the query pass.
- **No arbitrary filter combinators.** Use data tuples, `With<T>`,
  `Without<T>`, and tuples of those filters.

These limits keep a query cheap to reason about. When a task needs per-entity
identity, hold handles; when it needs a change notification, make the change
explicit through a marker component or an event.

## Related

- [Systems and queries](../concepts/ecs/systems-and-queries.md)
- [Write a system](systems.md)
- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
