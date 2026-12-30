# Cookbook

The Cookbook is the lookup section for “how do I do this?”. Concept pages
explain the model and keep one short example per idea; recipes show the complete
pattern, its variants, and the limits that matter when you use it.

## ECS recipes

| Goal | Recipe |
|------|--------|
| Create an entity and attach several components | [Spawn an entity](spawn-an-entity.md) |
| Replace or remove component values in setup | [Change or remove components](change-components.md) |
| Spawn, attach, detach, or despawn from a running system | [Change the world from a system](commands.md) |
| Store an entity handle and despawn it safely | [Keep track of an entity](entity-handles.md) |
| Keep one value for the whole app | [Use a resource](resources.md) |
| Choose between a function and a custom `System` | [Write a system](systems.md) |
| Iterate components with required and excluded filters | [Query components](query-components.md) |
| Send a fact from one system and react to it in another | [Send and consume events](events.md) |
| Move a group together or attach an object to a slot | [Group, parent, and attach objects](transform-hierarchy.md) |

## Engine recipes

| Goal | Recipe |
|------|--------|
| Make a 2D shape fall, collide, or move under simulation | [Add physics to an object](add-physics.md) |
| Give an existing 3D model a body and collider | [Add physics to an object](add-physics.md#3d-models-and-bodies) |

## How to read a recipe

Each recipe states the result first, then gives the setup and the system code
that belongs together. Variants are kept on the same page so related answers do
not scatter across the book.

The recipes describe the current API. Where a feature does not exist, they say
so and show the supported pattern instead of implying an equivalent.

## Related pages

- [The ECS is the engine](../concepts/ecs.md) for the mental model.
- [Coming from another engine](../coming-from/index.html) maps familiar engine
  concepts to Ignit pages.
- [Schedules and the frame](../concepts/schedules.md) for where systems run.
- [Descriptors and realization](../concepts/descriptors.md) for why engine
  data and rendered state are separate.
