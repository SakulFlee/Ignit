# Change or remove components

Components are values stored by type. Setting a new value replaces the old one;
there is no stack of values for the same type. These immediate operations use
`&mut World` and belong in setup or setup helpers.

## Replace one component

```rust
#[derive(Debug)]
struct Health(u32);

let enemy = ecs.spawn_bundle((Health(50), Enemy));

ecs.attach_component(&enemy, Health(25))
    .expect("the entity is still alive");
```

The entity has one `Health`, now `25`. Attaching returns `Err` if the entity
handle is stale. It does not fail because the component was already present.

## Attach or replace several components

`attach_bundle` behaves like `spawn_bundle` on an existing entity. Existing
component types are replaced; new ones are added:

```rust
ecs.attach_bundle(
    &enemy,
    (Health(10), Frozen, Speed(0.0)),
)
.expect("the entity is still alive");
```

The entity keeps any other components it had, such as `Enemy`. This is the
setup-time counterpart to queueing `Commands::attach_bundle` from a system.

## Remove a component

Detach by type:

```rust
ecs.detach_component::<Frozen>(&enemy)
    .expect("the Frozen store exists and the entity is alive");
```

Removing a component removes that capability. Without `Frozen`, the entity no
longer matches a `With<Frozen>` query. Removing `Health` does not despawn the
entity; it only removes the value.

`detach_component` returns an error for a stale entity or when no store for
that component type has ever been created. If the store exists but the entity
does not have the component, there is nothing to remove and the call succeeds.
Use `world.is_valid(&entity)` first when the handle may be stale, and only
detach a component type after it has been attached to something.

## Changing values over time

Setup can replace whole values. A running system should change values as part
of its update:

- a function system can take `&mut Health` for component-wise work;
- a query can take `Write<Health>` for filtered or multi-component updates;
- a targeted change to one entity can use `Commands::attach_component`, which
  replaces the component at the end of the schedule.

Do not use a setup helper from a system; systems receive a shared `&World`.
See [Change the world from a system](commands.md) and
[Query components](query-components.md).

## Related

- [Entities, components, and resources](../concepts/ecs/entities-components-resources.md)
- [Commands, events, and frame boundaries](../concepts/ecs/commands-events.md)
