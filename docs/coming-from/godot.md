# Coming from Godot

Godot scenes are trees of `Node`s with scripts and signals. Ignit has no node
tree: an entity is an identity, components are data, systems run behaviour, and
resources hold app-wide state. Signals map naturally to typed event queues;
scene composition maps to spawning entities with components.

## Concept map

| Godot | Ignit | Read |
|---|---|---|
| `Node` / node type | Entity with components; no node class or inheritance | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Script attached to a node | Data components plus systems that operate on them | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| `_process(delta)` | System in the game schedule; `DeltaTime` is a resource | [Write a system](../cookbook/systems.md) |
| `_physics_process(delta)` | No per-node callback; the physics module steps and gameplay writes intent | [Add physics to an object](../cookbook/add-physics.md) |
| `signal` / `emit_signal` / `connect` | Typed `Events<T>` queue and readers | [Send and consume events](../cookbook/events.md) |
| Autoload / singleton | Resource or module | [Use a resource](../cookbook/resources.md), [Writing a module](../extending/writing-a-module.md) |
| `Resource` configuration data | Resource or engine descriptor | [Descriptors and realization](../concepts/descriptors.md) |
| `PackedScene.instantiate()` / `queue_free()` | `spawn_bundle` / `despawn_entity`; `Commands` in systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| Groups | Marker components and `With`/`Without` query filters | [Query components](../cookbook/query-components.md) |
| `get_node` / `NodePath` | No path lookup; store an `Entity` handle or query components | [Keep track of an entity](../cookbook/entity-handles.md) |
| Node transform inheritance | Explicit transform logic; `Parent`/`Children` only records the relationship | [Patterns and pitfalls](../concepts/ecs/patterns.md) |
| Signal connections in the editor | Reader systems registered in a module | [Send and consume events](../cookbook/events.md) |
| UI control callbacks | Read `UiEvent`/`UiAction` in a system | [UI overview](../ui/README.md) |

## What changes

There is no scene tree to walk, no node path, and no per-node script lifecycle.
When a `_ready` equivalent is needed, spawn entities and attach their initial
components in a module's `setup`. When `_process` equivalent is needed, return
a system that reads the components it needs. A system does not belong to one
node; it selects all entities that match its components, which makes it easy to
update many objects without instancing a script for each.

Signals split into two ideas. Use an `Events<T>` queue for “this just
happened”, and use a component or resource for “this is currently true”. Event
readers are ordinary systems. A user-owned queue must be cleared after its
readers run, or consumed with `drain`; signals do not disappear automatically.
Physics, UI, and audio own their queues and republish them each frame.

Groups, tags, and node-type checks become components and filters. A marker
component replaces a group membership, and a query's `With`/`Without` filters
select the set a system processes. Finding a particular node becomes holding
its `Entity` handle or querying the component that identifies it. A despawned
handle is invalidated by generation rather than becoming a freed node path.

Instancing a packed scene becomes a spawning function or a bundle of initial
components. Procedural scene documents and UI documents provide data-driven
authoring where a scene file is useful, but there is no hidden runtime node
tree behind them. Rendering reads ECS components and descriptors.

The physics lifecycle also differs. A dynamic body's `Transform2D` or
`Position`/`Rotation` is written by physics, not by gameplay. Use velocity,
teleport requests, or a character controller as intent. For 3D models, the
rendered transform lives in `ModelInstances`; physics updates the selected
instance and sets `ModelDirty` when it changes. Node-style transform
inheritance is not implied by `Parent`/`Children`.
