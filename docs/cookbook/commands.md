# Change the world from a system

Systems see a shared world. Queue spawns, component changes, and despawns in
`Commands`; the runtime applies them after the schedule. This is the pattern
for any structural change after setup.

## Attach, replace, detach, and despawn

A custom system can hold the entity handle it targets:

```rust
use ignit::ecs::{Commands, ComponentAccess, Entity, System, World};

#[derive(Debug)]
struct Frozen;

#[derive(Debug)]
struct Burning;

struct FreezeEnemy {
    enemy: Entity,
    access: ComponentAccess,
}

impl FreezeEnemy {
    fn new(enemy: Entity) -> Self {
        Self {
            enemy,
            access: ComponentAccess::new()
                .writes::<Frozen>()
                .writes::<Burning>(),
        }
    }
}

impl System for FreezeEnemy {
    fn name(&self) -> &str {
        "freeze_enemy"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, _world: &World, commands: &mut Commands) {
        commands.attach_component(&self.enemy, Frozen);
        commands.detach_component::<Burning>(&self.enemy);
    }
}
```

`attach_component` replaces an existing component of that type or adds a new
one. `attach_bundle` does the same for a tuple. `detach_component::<T>` removes
a type, and `despawn_entity` removes the entity and all its components.

These calls queue operations in order. A detach followed by an attach in the
same buffer is applied in that order. Attaching `Burning` again later in the
buffer replaces the earlier value.

Declare the component types the system changes so commands affecting the same
types are ordered rather than batched together. Types read directly from
`world` need their normal read/write declarations too.

## Spawn and refer to the new entity

`spawn_entity` and `spawn_bundle` return a placeholder that later commands in
**the same buffer** can use:

```rust
use ignit::cgmath::Point3;

let pickup = commands.spawn_bundle((
    Pickup,
    Position(Point3::new(2.0, 1.0, 0.0)),
));
commands.attach_component(&pickup, Spin(1.5));
commands.attach_bundle(&pickup, (Health(10),));
```

The placeholder is not a live entity. It only resolves when this buffer is
flushed. It is not the real handle after the flush, so do not save it in a
resource or another component and use it next frame.

A real handle is available when you spawn during setup with `&mut World`.
When an entity is created at runtime, identify it with a marker component and
find it in a later system, or create the long-lived entity during setup and
reuse it.

## What is visible this frame

The queue is flushed after the game schedule. No system in the current pass
sees the new entity or the replaced component, even if it runs later in
registration order.

```text
system queues Commands
    -> other systems run with the old world
    -> schedule finishes
    -> Commands flush
    -> next frame sees the new world
```

Direct value changes are different: a function or query that writes an existing
component changes it during its system, and later conflicting systems see the
new value. Resource changes and event sends are also immediate data operations.
Only structural world changes are deferred through `Commands`.

If a system appears to act on a change one frame late, check whether that
change went through `Commands`. If a value change really must be visible to a
later reader in the same frame, give the writer and reader the same component
or resource type in their access sets and register the writer first.

## Related

- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
- [Keep track of an entity](entity-handles.md)
- [Send and consume events](events.md)
