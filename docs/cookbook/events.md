# Send and consume events

Use an event queue to report a fact from one system and let other systems react
to it. Events are typed, per-frame notifications; persistent state still lives
in components and resources.

## Define and insert a queue

```rust
# extern crate ignit;
use ignit::app::Module;
use ignit::ecs::{Events, System, World};
use ignit::wgpu::{Device, Queue};

#[derive(Debug)]
struct Damaged {
    amount: f32,
}

struct Game;

impl Module for Game {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        ecs.insert_resource(Events::<Damaged>::new());
        vec![]
    }
}
```

Each event type has its own queue resource. Inserting it in setup is enough;
the queue grows as events are sent and keeps them until a system clears or
drains it.

## Send, read, and clear

```rust
# extern crate ignit;
use ignit::ecs::{Events, IntoSystem, Res, ResMut, System, World};

#[derive(Debug)]
struct Damaged {
    amount: f32,
}

fn emit_damage(mut events: ResMut<Events<Damaged>>) {
    // Replace this condition with the game rule that triggers damage.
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

fn setup_systems(ecs: &mut World) -> Vec<Box<dyn System>> {
    ecs.insert_resource(Events::<Damaged>::new());
    let emit: Box<dyn System> = emit_damage.into_system();
    let read: Box<dyn System> = show_damage.into_system();
    let clear: Box<dyn System> = clear_damage.into_system();
    vec![emit, read, clear]
}
```

`send` appends to the queue. `read` iterates everything in it without removing
anything, so several systems can read the same fact. `clear` removes the whole
queue.

Register the systems in producer → readers → clear order. The
`setup_systems` function above does this by returning `[emit, read, clear]`.

Writing and reading the same event type conflicts on the resource, so those
systems run in registration order even though the access is a resource rather
than a component. Two readers of the same type may run in parallel.

The `emit_damage` example sends once every tick so the pattern is easy to see.
In a game, call `send` only inside the branch where the event actually occurs.

## Consume once with drain

If there is exactly one consumer and the event should not survive that read,
use `drain` instead of `read` plus `clear`:

```rust
# extern crate ignit;
use ignit::ecs::{Events, ResMut};

#[derive(Debug)]
struct Damaged {
    amount: f32,
}

fn apply_damage(mut events: ResMut<Events<Damaged>>) {
    for event in events.drain() {
        let _ = event.amount;
    }
}
```

`drain` takes `&mut Events<T>`, so it represents exclusive consumption. Do not
combine it with additional readers: whichever consumer runs first empties the
queue, and the others miss the events.

If an event carries an `Entity`, the reader can use that handle to find or
target the entity, just as in any other system. Events are values; an event
does not keep its entity alive.

## Engine-owned events

Physics publishes `Events<CollisionEvent2D>` and `Events<CollisionEvent3D>`;
UI publishes `Events<UiEvent>`; audio uses `Events<AudioEvent>` requests. Those
queues are owned and cleared by their modules. Read them like any other event
queue, but do not clear or drain an engine-owned queue, because other systems
may still need to read it.

Read [Collision events](add-physics.md#read-collision-events) for the physics
pattern. The same access and registration rules apply to any event type.

## Do not use events for state

A missed event must not lose persistent state. Store current health in a
component, a score in a resource, and a selection in a component or resource.
Publish `Damaged` when health drops; do not make the reader reconstruct the
current health from a list of damage events. Events describe transitions,
state describes what is true now.

Forget to clear a user-owned queue and its events will be delivered again on
the next tick. `read` plus a final `clear` is the multi-reader pattern; `drain`
is the single-consumer pattern.

## Related

- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
- [Write a system](systems.md)
- [Add physics to an object](add-physics.md)
