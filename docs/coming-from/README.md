# Coming from another engine

These pages are orientation, not tutorials. They map familiar engine concepts
to Ignit and point to the page that explains the difference or shows the
pattern. The engine pages are short on purpose; the concepts and Cookbook own
the details.

## The shared mental shift

Most engines start with an object: a `GameObject`, `Actor`, `Node`, or entity
with attached scripts. Ignit starts with data and systems:

- An **entity** is only an identity. Its capabilities come from components
  attached to it.
- **Behaviour** lives in systems, not in methods attached to an object. A
  system is selected by the component data it needs, not by a class it
  inherits from.
- **There is no scene graph.** Entities do not form a tree that transforms them
  automatically. Parent/child components exist, but transform propagation and
  ownership cleanup are gameplay code.
- **There is no lookup by name or path.** Systems store `Entity` handles or
  query component data. Despawned handles are rejected through their
  generation.
- **Setup and runtime differ.** Setup changes the world immediately. Systems
  queue structural changes through `Commands`, applied after the schedule.
- **Engine features are ECS data.** Camera, lighting, rendering, physics, UI,
  and audio all read and write components and resources in the same world.

The [ECS chapter](../concepts/ecs.md) explains these ideas in full. The
[Cookbook](../cookbook/index.html) shows how to do specific things.

## Common mappings

| Familiar idea | Ignit starting point |
|---|---|
| Object / actor / node with a transform and scripts | Entity with components; behaviour in systems |
| Update / tick callback on an object | System in the game schedule |
| Prefab, scene, blueprint, or node scene | Spawn code or bundle, procedural scene builder, or UI document, depending on the content |
| Singleton / manager / autoload | Resource inserted by a module |
| Signal / delegate / event dispatcher | Typed `Events<T>` queue |
| Object instantiate and destroy | `spawn_bundle` and `despawn_entity`; through `Commands` from systems |
| Find object by name or path | Store or recover an `Entity` handle; query components |
| Physics body and collider | Body and collider components, with gameplay writing movement intent |
| Object tree transform inheritance | Not automatic; calculate it explicitly |

## Engine pages

- [Unity](unity.md)
- [Unreal Engine](unreal.md)
- [Godot](godot.md)
- [Bevy](bevy.md)

The Bevy page is the most technical because both engines are ECS-first; it
includes the Bevy features that Ignit does not provide today.

If your engine is not listed, the shared shift above and the
[Cookbook](../cookbook/index.html) apply. The main questions to ask are: what is
identity, where does behaviour live, how is global state stored, and who owns
the transform or rendered pose?
