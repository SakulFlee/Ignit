# Commands, events, and frame boundaries

Two distinctions explain most surprises in systems:

- **Immediate versus deferred.** Setup has `&mut World`. A running system has
  `&World`, so structural changes go through a command buffer.
- **State versus notification.** Components and resources hold state. Events
  describe something that happened during a frame.

## Immediate changes in setup

`setup` receives `&mut World` and can change its structure at once:

```rust
# extern crate ignit;
use ignit::ecs::World;

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Frozen;

let mut ecs = World::new();
let enemy = ecs.spawn_bundle((Enemy, Health(50)));
ecs.attach_component(&enemy, Frozen).expect("valid entity");
ecs.detach_component::<Frozen>(&enemy).expect("store exists");
ecs.despawn_entity(&enemy);
```

Changes are visible to the next operation immediately. This is the right place
to build the initial scene, insert resources, and create entities whose handles
must be kept in a system.

## Deferred commands in systems

A system receives a shared world and a `Commands` buffer. `Commands` mirrors
the structural operations: `spawn_entity`, `spawn_bundle`, `attach_component`,
`attach_bundle`, `detach_component`, and `despawn_entity`.

```rust
# extern crate ignit;
use ignit::ecs::{Commands, World};

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct Frozen;

let mut world = World::new();
let enemy = world.spawn_bundle((Enemy,));
let mut commands = Commands::new();
commands.attach_component(&enemy, Frozen);
commands.detach_component::<Enemy>(&enemy);
commands.despawn_entity(&enemy);
```

Commands are applied in order after the game schedule finishes. Other systems
in the same pass do not see a command's effect. The runtime flushes each
system's buffer in batch order. A queued value change to a component is
therefore visible on the next frame, whereas a direct value change through a
query is visible immediately (subject to access ordering).

Spawning returns an entity placeholder so later commands in the same buffer can
target it:

```rust
# extern crate ignit;
use ignit::cgmath::Point3;
use ignit::ecs::Commands;
use ignit::ecs_bridge::Position;

#[derive(Debug)]
struct Pickup;

#[derive(Debug)]
struct Spin(f32);

#[derive(Debug)]
struct Health(u32);

let mut commands = Commands::new();
let pickup = commands.spawn_bundle((Pickup, Position(Point3::new(2.0, 1.0, 0.0))));
commands.attach_component(&pickup, Spin(1.5));
commands.attach_bundle(&pickup, (Health(10),));
```

The placeholder is a key into that command buffer, not a handle to a live
entity. It becomes invalid when the buffer is flushed and must not be stored for
later frames. To keep a handle across frames, spawn the entity during setup and
store the returned `Entity`. For runtime-created entities, identify them with a
marker component and locate them later, or create the entity that owns the
long-lived handle during setup.

Resources and events are not structural world data. Getting a resource handle
and mutating its value or sending an event takes effect immediately. A system
declares a write of that resource or event type so conflicting systems remain
ordered.

## Events are per-frame queues

[`Events<T>`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html) is a
typed queue stored as a resource. Define the event as plain data:

```rust
# extern crate ignit;
use ignit::ecs::{Events, World};

#[derive(Debug)]
struct Damaged {
    amount: f32,
}

let mut ecs = World::new();
ecs.insert_resource(Events::<Damaged>::new());
```

A function system can send an event with `ResMut<Events<T>>`:

```rust
# extern crate ignit;
use ignit::ecs::{Events, Res, ResMut};

#[derive(Debug)]
struct Damaged {
    amount: f32,
}

fn damage_player(mut events: ResMut<Events<Damaged>>) {
    events.send(Damaged { amount: 15.0 });
}

fn show_damage(events: Res<Events<Damaged>>) {
    for event in events.read() {
        let _ = event.amount;
    }
}

fn clear_damage(mut events: ResMut<Events<Damaged>>) {
    events.clear();
}
```

Readers call `events.read()`, which iterates every queued event without
removing it. Use `events.clear()` after all readers have run, or `events.drain()`
when there is a single consumer that should consume the queue. `read()` is the
right choice when several systems need to react to the same fact.

Register the cleanup after every reader. Sending and reading the same event
type conflict on the resource access, so those systems run in registration
order; two readers can run in parallel and still see the whole queue. If nobody
clears a user-owned queue, its events remain and are read again next frame.

Some engine systems own their event queues. Physics publishes
`Events<CollisionEvent2D>` and `Events<CollisionEvent3D>`; UI and audio publish
their own. Those systems clear and republish their queues as part of their
update. Gameplay should read and react to engine-owned events, never clear them.

Events are notifications, not state. A dropped or late reader must not change
the outcome of the simulation. Store persistent facts in a component or
resource and use an event only to report a transition.

## API reference

- [`Commands`](https://docs.rs/ignit/latest/ignit/ecs/struct.Commands.html)
- [`Events`](https://docs.rs/ignit/latest/ignit/ecs/struct.Events.html)
- [`World`](https://docs.rs/ignit/latest/ignit/ecs/struct.World.html)
