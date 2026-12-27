# Coming from Unity

Unity centres on `GameObject`s that carry components and `MonoBehaviour`
scripts. Ignit keeps the composition idea but separates identity, data, and
behaviour completely: an entity is an identity, components are plain data, and
systems hold the code.

## Concept map

| Unity | Ignit | Read |
|---|---|---|
| `GameObject` | `Entity` identity plus attached components | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| Built-in component | Component type attached to an entity | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `MonoBehaviour` fields | Data components; no script component owns behaviour | [Systems and queries](../concepts/ecs/systems-and-queries.md) |
| `MonoBehaviour.Update` | System in the game schedule, not a per-object callback | [Write a system](../cookbook/systems.md) |
| `FixedUpdate` | Physics module step; gameplay writes movement intent | [Add physics to an object](../cookbook/add-physics.md) |
| `Transform` | `Position`/`Rotation` or `Transform2D` for gameplay; rendered 3D models also use `ModelInstances` | [Descriptors and realization](../concepts/descriptors.md) |
| `Instantiate` / `Destroy` | `spawn_bundle` / `despawn_entity`; `Commands` in systems | [Spawn an entity](../cookbook/spawn-an-entity.md), [Change the world from a system](../cookbook/commands.md) |
| `GetComponent`, tags, `FindObjectOfType` | Stored `Entity`, marker components, queries, component stores | [Query components](../cookbook/query-components.md), [Keep track of an entity](../cookbook/entity-handles.md) |
| `OnCollisionEnter` / trigger callbacks | `Events<CollisionEvent3D>` or `CollisionEvent2D` | [Add physics to an object](../cookbook/add-physics.md) |
| `ScriptableObject` | Resource or descriptor | [Use a resource](../cookbook/resources.md) |
| Coroutine | Component or resource state advanced by a system | [Write a system](../cookbook/systems.md) |
| Scene | Spawn code in a module; procedural scene documents also exist | [Your first app](../getting-started/first-app.md), [Assets and the content pipeline](../concepts/assets.md) |
| UI button callback | Read `UiEvent`/`UiAction` in a system | [UI overview](../ui/README.md) |

## What changes

There is no component method that runs for its object. A `MonoBehaviour` that
owns health, a timer, and movement usually becomes several data components plus
one or more systems. A system can update every entity with a component in one
pass, which is why there is no per-object `Update` call to enable or disable.
Use a marker component and a `Without<Disabled>` filter when behaviour must be
conditional.

`GetComponent` is replaced by typed access. A system that already has an
`Entity` reads its component store or queues a replacement; a system that wants
all matching entities uses a query. Tags become marker components, and named
object search becomes a stored handle or an explicit scan.

The biggest engine-specific difference is that a visible 3D model is not moved
by writing a transform component alone. `ModelInstances` holds the rendered
instance transforms; physics writes the selected instance, and gameplay updates
it directly with `ModelDirty` when no physics body owns it. Hierarchy is also
not built in: `Parent` and `Children` do not propagate transforms.

No `GameObject` class hierarchy exists, so prefab-style inheritance becomes
spawn functions and bundles. A prefab that can vary at runtime is a regular
piece of data or configuration; a fixed composition is a function that spawns
the entity and attaches its components.
