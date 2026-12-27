# Write a system

A system is code that runs in the game schedule. Use a function when the job
fits its parameter model; implement `System` when the job needs a query,
stored state, an entity handle, or full access to the world.

## Function system

A function takes component references, resources, or commands. The ECS derives
its access from the parameter types and calls it each schedule tick.

```rust
# extern crate ignit;
use ignit::ecs::{Commands, Res};
use ignit::ecs_bridge::DeltaTime;

#[derive(Debug, Clone)]
struct Spin(f32);

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct Health(u32);

fn spin(spin: &mut Spin, delta: Res<DeltaTime>) {
    spin.0 += delta.0 as f32;
}

fn spawn_wave(commands: &mut Commands) {
    commands.spawn_bundle((Enemy, Health(75)));
}
```

`spin` runs for every entity that has `Spin`. It changes each matching value
in place. It does not run for a particular entity and cannot filter by a marker
component. A component taken as `&mut` by a function system must implement
`Clone`; the system snapshots that component store and merges the changes back.
A query write in a custom system does not need `Clone`.

`spawn_wave` runs once per tick because it has no component parameter. A
function with no components and only resources also runs once.

Function systems can mix component references with `Res`, `ResMut`, and
`Commands` in the combinations supported by the ECS crate. They cannot take a
`Query` or inspect arbitrary entity identity.

## Custom `System`

Implement the trait when the system has state to keep, needs to target a
specific entity, or wants a query:

```rust
# extern crate ignit;
use ignit::ecs::{
    Commands, ComponentAccess, Query, Read, System, With, World, Write,
};

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

#[derive(Debug)]
struct Player;

struct HealPlayers {
    access: ComponentAccess,
}

impl HealPlayers {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<Regen>()
                .reads::<Player>()
                .writes::<Health>(),
        }
    }
}

impl System for HealPlayers {
    fn name(&self) -> &str {
        "heal_players"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let mut query: Query<(Write<Health>, Read<Regen>), With<Player>> =
            Query::new(world);
        for (health, regen) in query.iter() {
            health.0 = health.0.saturating_add(regen.0 as u32);
        }
    }
}
```

The `run` method receives `&World` and a fresh `Commands` buffer. Values
changed through a query or store are updated during the system. Spawns,
despawns, attaches, and detaches are queued in `commands` for after the
schedule.

The access declaration must include every component and resource type the
system reads or writes, including filter components and types changed through
queued commands. It drives conflict batching:

- read + read is allowed in parallel;
- write + read or write + write conflict and run in registration order;
- disjoint types can run in parallel.

## Return systems from a module

A `Module::setup` returns boxed systems. Convert a function with
`IntoSystem::into_system` and box a custom system:

```rust
# extern crate ignit;
use ignit::ecs::{
    Commands, ComponentAccess, IntoSystem, Query, Read, Res, System, With, World, Write,
};
use ignit::ecs_bridge::DeltaTime;

#[derive(Debug, Clone)]
struct Spin(f32);

fn spin(spin: &mut Spin, delta: Res<DeltaTime>) {
    spin.0 += delta.0 as f32;
}

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

#[derive(Debug)]
struct Player;

struct HealPlayers {
    access: ComponentAccess,
}

impl HealPlayers {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<Health>()
                .reads::<Regen>()
                .reads::<Player>(),
        }
    }
}

impl System for HealPlayers {
    fn name(&self) -> &str {
        "heal_players"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let mut query: Query<(Write<Health>, Read<Regen>), With<Player>> = Query::new(world);
        for (health, regen) in query.iter() {
            health.0 = health.0.saturating_add(regen.0 as u32);
        }
    }
}

fn setup_systems(ecs: &mut World) -> Vec<Box<dyn System>> {
    ecs.insert_resource(DeltaTime(1.0 / 60.0));
    let spin: Box<dyn System> = spin.into_system();
    vec![spin, Box::new(HealPlayers::new())]
}
```

Modules are merged into one game schedule in registration order. Independent
systems may run together, so do not rely on order between systems that do not
conflict. Register infrastructure such as physics before gameplay that writes
its intent. See [Schedules and the frame](../concepts/schedules.md) for the
module lifecycle and frame order.

## Which one?

| Need | Use |
|------|-----|
| Update every entity with certain components using the same formula | Function system |
| Run once per tick from a resource or emit commands | Function system |
| Filter with `With`/`Without` | Custom `System` with `Query` |
| Keep state between frames, such as a target handle or timer | Custom `System` |
| Read a resource and inspect its `Option` | Custom `System` |
| Target one stored entity and queue changes | Custom `System` |

## Related

- [Systems and queries](../concepts/ecs/systems-and-queries.md)
- [Query components](query-components.md)
- [Change the world from a system](commands.md)
- [Writing a module](../extending/writing-a-module.md)
