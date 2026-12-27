# Coming from Unreal Engine

Unreal applications are built from `UObject`s, `Actor`s, components, and
subsystems, with behaviour commonly assembled in Blueprints. Ignit has a much
smaller core: an entity is an identity, components are data, resources hold
world-wide values, and systems contain all logic.

## Concept map

| Unreal | Ignit | Read |
|---|---|---|
| `Actor` in a level | Entity with components | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Actor component / scene component | Component data; there is no attached behaviour object | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `Tick` / actor update | System in the game schedule | [Write a system](../cookbook/systems.md) |
| `SpawnActor` / `DestroyActor` | `spawn_bundle` / `despawn_entity`; `Commands` in systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| `GameInstance`, `WorldSubsystem`, `GameState` | Resource or module | [Use a resource](../cookbook/resources.md), [Writing a module](../extending/writing-a-module.md) |
| Delegate / dispatcher | Typed `Events<T>` queue | [Send and consume events](../cookbook/events.md) |
| `FindActor`, tags, interfaces | Stored `Entity`, marker components, queries | [Query components](../cookbook/query-components.md) |
| `USTRUCT` / `UCLASS` data | Plain Rust data; components need `Debug + Send + Sync` | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Blueprint graph | Systems written in Rust; routine variation comes from data components and resources | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| Physics body / collision component | Physics components; gameplay writes intent | [Add physics to an object](../cookbook/add-physics.md) |
| Actor transform | `Position`/`Rotation` for gameplay; rendered 3D uses `ModelInstances` | [Descriptors and realization](../concepts/descriptors.md) |
| `UObject` lifetime / garbage collection | `Entity` handles and `World` ownership; resources are cleared with the world | [Keep track of an entity](../cookbook/entity-handles.md) |

## What changes

There is no actor class hierarchy, reflection system, Blueprint VM, or
per-actor tick by default. An actor's capabilities are components attached to
an entity, and its behaviour is systems that select those components. A
“custom actor type” becomes a small spawn helper or bundle plus the systems
that understand its data.

Gameplay framework concepts such as game mode, player controller, and pawn are
not built-in classes. They become ordinary components and systems, with
world-wide selection or rules stored in a resource. That is more code up front,
but it also means rendering, physics, audio, and UI do not need special actor
subclasses.

Lifetime is explicit. There is no garbage collector tracing actor references;
despawning invalidates the `Entity`, and stale handles are rejected by
generation. Holding an entity handle does not keep it alive. Long-lived
objects are normally spawned in setup and their handles passed to systems;
runtime spawns return command placeholders only until the schedule ends.

Transforms need the same attention as in Unity. Components such as `Position`
and `Rotation` describe gameplay state, while a rendered 3D model reads its
selected transform from `ModelInstances`. A physics body owns its simulated
pose, so gameplay writes velocity, teleport, or character intent instead of
editing the rendered transform. Parent/child components do not inherit
transforms automatically.

Finally, data assets and settings take the form of plain Rust values,
descriptors, or resources rather than reflected asset classes. Engine
descriptors are realized into GPU state and carry dirty flags; gameplay code
does not hold `wgpu` objects in components.
