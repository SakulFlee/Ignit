# Patterns and pitfalls

Most ECS mistakes come from carrying a scene-graph or object-oriented habit
into a world of data and systems. These rules cover the patterns that matter
most in Ignit.

## Model capabilities as components

Prefer several small components over one type that holds everything about an
entity:

```rust
# extern crate ignit;
use ignit::ecs::World;

#[derive(Debug)]
struct Position([f32; 3]);

#[derive(Debug)]
struct Velocity([f32; 3]);

#[derive(Debug)]
struct Health(u32);

#[derive(Debug)]
struct Enemy;

#[derive(Debug)]
struct EnemyData {
    position: Position,
    velocity: Velocity,
    health: u32,
}

let mut world = World::new();
let pos = Position([0.0, 1.0, 0.0]);
let vel = Velocity([1.0, 0.0, 0.0]);

// Easier to query and compose.
world.spawn_bundle((pos, vel, Health(100), Enemy));

// Harder to query without walking an object graph.
world.spawn_bundle((EnemyData {
    position: Position([0.0, 1.0, 0.0]),
    velocity: Velocity([1.0, 0.0, 0.0]),
    health: 100,
},));
```

Markers such as `Player`, `Enemy`, and `Frozen` are useful components. A system
that wants “frozen enemies” asks for `(With<Enemy>, With<Frozen>)` without
adding a boolean to every enemy type.

The same applies to behaviour. A weapon's cooldown is data; the system that
decrements cooldowns and the system that fires when it reaches zero are
separate pieces of code.

## Use resources for global state, not misplaced components

A resource is the right tool for settings, the active camera, a score counter,
or a subsystem that must exist once. If a value naturally belongs to every
individual entity, keep it on those entities even if only one entity currently
has it.

Resource access is by type. Two unrelated systems that both read `GameSettings`
do not conflict. One that writes `GameSettings` conflicts with every reader,
which is usually what you want.

Guard against missing resources when writing systems that may run before their
module is registered. Function systems silently skip when a parameter resource
is absent; direct `world.get_resource` returns `Option`.

## Hold entity handles, not entity indexes

An `Entity` includes a generation. The raw `index` does not. Storing an index
lets a despawned entity's slot be reused under the same number, producing an
accidental write to the wrong entity. Use `Entity` values and check
`world.is_valid` when a handle may outlive its entity.

Handles become stale when their entity is despawned. Systems should clear or
replace stale handles rather than continuing to target them. Despawning a
parent does not remove its children automatically; clean up `Parent` and
`Children` relationships explicitly when ownership matters.

Remember that `Commands` returns placeholders for entities spawned at runtime.
A real long-lived handle is obtained from setup's `&mut World`, or by locating
the entity later through a marker.

## Structure changes go through Commands

In `setup`, mutate the world directly. In a system, use `Commands` for spawns,
despawns, attaches, detaches, and bundle changes. The queue is applied after
the schedule, so do not expect another system in the same pass to see the
entity. Write gameplay logic around that boundary instead of trying to observe
the change immediately.

Commands are ordered within a buffer, so attaching to a placeholder and then
attaching another component in the same buffer works. Holding the placeholder
beyond the flush does not.

## Make conflicts explicit

The access declaration is part of a custom system's behaviour. A system that
writes `Health` and a system that reads it must conflict, or the scheduler may
run them together. Declare filters and resources too when the system touches
them.

Independent systems are allowed to run in parallel. Do not depend on incidental
execution order for systems that do not conflict. If one result must feed
another in the same frame, either make the data dependency explicit through a
written/read type, or consider whether one system should do both steps.

Registration order is significant for modules: register physics before
gameplay that writes physics intent, and register audio after systems that
update listener and emitter poses.

## Engine state is realized, not directly owned

Components describe, the engine realizes:

- A visible 3D model is rendered from the engine's model components, and
  physics writes a simulated body's pose back to that rendered model. Adding a
  gameplay `Position` or `Rotation` to an arbitrary entity does not by itself
  make it visible or move a rendered model.
- A [`Shape2D`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Shape2D.html)
  and [`Transform2D`](https://docs.rs/ignit/latest/ignit/ecs_bridge/struct.Transform2D.html)
  describe a 2D shape. The scene module extracts them; 2D physics can derive a
  collider from the shape.
- A physics body owns its simulated pose. Write intent such as `Velocity3D`,
  `TeleportRequest3D`, or a character controller's desired velocity instead of
  writing a dynamic body's transform.
- Descriptors are plain data. Changing one and setting its dirty flag asks a
  realization system to update GPU state; gameplay code does not hold GPU
  handles in components.

These are ordinary ECS patterns, but the responsibilities are deliberately
separated. A “move” in gameplay might update an intent component, let physics
produce the pose, and then let realization update the rendered model.

## Events report; state decides

Use events for “this happened” and components or resources for “this is
currently true”. A system that misses an event should not lose the game state.
If a value must survive across frames, store it. If several systems must react
to one occurrence, publish an event and let them read it before the owner
clears it.

Events do not persist for you. User-owned queues need a reader and a clear (or
a single `drain` consumer); engine-owned queues are managed by their systems.

## Hierarchy propagates transforms, not ownership

`Parent` and `Children` express structural nesting, and the transform pass
propagates `LocalTransform` into `GlobalTransform` when entities join the
hierarchy. It does not recursively despawn children, clone components, or make
physics bodies follow a moving frame. Use `Slots` and `Attachment` for runtime
followers such as a held object or a rider, and keep physics-owned bodies at
the root unless you deliberately drive them through physics constraints or
kinematic targets. `Parent` and attachment helpers reject cycles.

## Read the access boundary

If behaviour seems one frame late, check whether it went through `Commands`.
If a system runs when it should not, or misses data, check that its resource
was inserted and that a custom system declared every component and resource it
touches. Those two checks explain most scheduling and visibility problems in
an Ignit game.
