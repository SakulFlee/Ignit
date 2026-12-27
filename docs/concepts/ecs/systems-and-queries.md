# Systems and queries

Systems are the only place behaviour lives. Ignit has two ways to write one:

- a **function system** for a small job over component values or resources;
- a **custom `System`** when the job needs queries, entity identity, stored
  state, or a mix of world access and deferred commands.

Both end up in the game schedule. A module returns them from `setup`; the
runtime merges them with every other module's systems.

## Function systems

A function system takes component references and/or resource and command
parameters. The ECS builds the access set from the signature.

```rust
# extern crate ignit;
#[derive(Debug, Clone)]
struct Velocity(f32);

#[derive(Debug)]
struct Drag(f32);

fn apply_drag(velocity: &mut Velocity, drag: &Drag) {
    velocity.0 *= 1.0 - drag.0;
}
```

The ECS calls this once for each entity that has both `Velocity` and `Drag`.
Order among those entities is unspecified. A component is a value, not an
object method, so the function does not receive the entity handle. A component
taken as `&mut` by a function system must implement `Clone`; the system works
on a snapshot of that component store and merges it back. A query write in a
custom system does not have that requirement.

Functions can also take resources and commands:

```rust
# extern crate ignit;
use ignit::ecs::{Commands, Res, ResMut};

#[derive(Debug)]
struct Elapsed(f32);

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct WaveNumber(u32);

fn tick_timer(mut elapsed: ResMut<Elapsed>) {
    elapsed.0 += 1.0;
}

fn report(elapsed: Res<Elapsed>) {
    // Runs once per schedule tick while the resource exists.
    let _ = elapsed.0;
}

fn spawn_wave(commands: &mut Commands) {
    commands.spawn_bundle((Enemy, WaveNumber(1)));
}
```

Function systems support up to four component references, plus resource and
command parameters in the forms implemented by the ECS crate. They are the
shortest choice for component-wise updates, resource-only bookkeeping, and
simple command producers. They cannot run a filtered query or inspect an
arbitrary entity.

If a required component store or resource does not exist, a function system
returns without running its body. A misspelled resource type therefore fails
silently; check types against the module that inserts it.

## Queries

[`Query`](https://docs.rs/ignit/latest/ignit/ecs/struct.Query.html) walks
entities that match component data and filters. It is constructed from a
shared `&World`:

```rust
# extern crate ignit;
use ignit::ecs::{Query, Read, With, Without, World, Write};

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Regen(f32);

#[derive(Debug)]
struct Player;

#[derive(Debug)]
struct Dead;

fn regenerate_players(world: &World) {
    let mut query: Query<(Write<Health>, Read<Regen>), (With<Player>, Without<Dead>)> =
        Query::new(world);

    for (health, regen) in query.iter() {
        health.0 = health.0.saturating_add(regen.0 as u32);
    }
}
```

`Read<T>` and `Write<T>` request the component data. `With<T>` and `Without<T>`
are filters; combined filters are tuples. `Write<Health>` gives mutable access
to each matching value directly, without a command. A system using this query
must declare that it writes `Health` so the scheduler does not run a conflicting
system alongside it.

Queries do **not** yield an entity handle. Their item is only the requested
component data. There are also no `Changed`/`Added` filters or entity-ID
selectors in this query API. If a system needs to modify one specific entity,
store its `Entity` handle and read its component store, or target the change
through `Commands`. If change detection is needed, store the previous value or
a dirty marker yourself.

Queries can also be created in setup with `&mut World` coerced to `&World` for
initialization work. Their main use is inside a custom system, where the
system already has the world.

## Custom systems

Implement [`System`](https://docs.rs/ignit/latest/ignit/ecs/trait.System.html)
when a function is not enough. A custom system has:

- a name for diagnostics;
- an access declaration;
- a `run(&mut self, world: &World, commands: &mut Commands)` method.

It can keep state between frames, hold entity handles, run queries, read or
write resources, and queue structural changes.

```rust
# extern crate ignit;
use ignit::ecs::{ComponentAccess, Commands, Query, Read, System, With, World, Write};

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

The access set must match what `run` actually touches. Component and resource
types share the same declaration; add `.reads::<T>()` or `.writes::<T>()` for
each one. It is not a lifetime guard, it is the scheduling contract. A missing
write declaration lets the scheduler treat two conflicting systems as
independent.

The world passed to `run` is shared, not mutable. Changing existing component
values through a query or store is immediate; spawning, attaching, detaching,
and despawning are queued in `commands` and applied after the schedule. See
[Commands, events, and frame boundaries](commands-events.md).

## Scheduling and ordering

Systems are grouped into conflict batches. If one system writes a type that
another reads or writes, they cannot share a batch and run in registration
order. Two systems that only read the same type, or touch disjoint types, may
run in parallel.

That has two consequences:

- register infrastructure before gameplay that uses it;
- do not rely on one system seeing another's work unless their access sets
  conflict, or they are explicitly ordered in a schedule you build yourself.

Most gameplay is easier to reason about when systems communicate through
components or events rather than relying on incidental order. `Commands` are
flushed after the schedule, so structural changes made in one system are not
visible to another system in the same pass.

## API reference

- [`System`](https://docs.rs/ignit/latest/ignit/ecs/trait.System.html)
- [`ComponentAccess`](https://docs.rs/ignit/latest/ignit/ecs/struct.ComponentAccess.html)
- [`Query`](https://docs.rs/ignit/latest/ignit/ecs/struct.Query.html)
- [`Res`](https://docs.rs/ignit/latest/ignit/ecs/struct.Res.html) and
  [`ResMut`](https://docs.rs/ignit/latest/ignit/ecs/struct.ResMut.html)
