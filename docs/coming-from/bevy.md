# Coming from Bevy

Bevy and Ignit are both ECS-first Rust engines, so the broad shape is familiar:
apps compose plugins, plugins add resources and systems, systems query
components, and `Commands` defers structural changes. Ignit's ECS is much
smaller and has its own registration style and several deliberate limits.

## Concept map

| Bevy | Ignit | Read |
|---|---|---|
| `App` | `ignit::app::App` | [Schedules and the frame](../concepts/schedules.md) |
| `Plugin` | `Module`; `setup` builds initial state and returns systems | [Writing a module](../extending/writing-a-module.md) |
| `#[derive(Component)]` | Plain data type; any `Debug + Send + Sync` value is a component | [Entities, components, and resources](../concepts/ecs/entities-components-resources.md) |
| `Bundle` derive | Tuple of components, up to twelve; no required components | [Spawn an entity](../cookbook/spawn-an-entity.md) |
| `add_systems(Update, ...)` | Return systems from a module; setup returns boxed systems | [Write a system](../cookbook/systems.md) |
| `Startup` schedule | `Module::setup` with `&mut World` | [Schedules and the frame](../concepts/schedules.md) |
| `Query<...>` system parameter | `Query::new(world)` inside a custom `System`, not a function parameter | [Query components](../cookbook/query-components.md) |
| `Res<T>` / `ResMut<T>` system parameters | Same names, supported by function systems and custom systems | [Use a resource](../cookbook/resources.md) |
| `Local<T>` system parameter | A field on the custom `System` struct | [Write a system](../cookbook/systems.md) |
| `Commands` | `Commands` buffer passed to systems, flushed after the schedule | [Change the world from a system](../cookbook/commands.md) |
| `EventWriter` / `EventReader` | `ResMut<Events<T>>` to send; `Res<Events<T>>` to read; clear or drain yourself | [Send and consume events](../cookbook/events.md) |
| `Time` | `DeltaTime` and `TotalTime` resources | [Schedules and the frame](../concepts/schedules.md) |
| Asset handles / `AssetServer` | Descriptors and file-backed asset loading | [Assets and the content pipeline](../concepts/assets.md) |

## Registration and systems

There is no builder where each system names its schedule and ordering group.
A module's `setup` returns the systems that belong to the game schedule, and
the runtime merges all modules in registration order. A function system can be
boxed with `IntoSystem::into_system`; a custom `System` uses `Box::new`. The
frame adds UI, input, physics, audio, and rendering phases around that game
schedule; see [Schedules and the frame](../concepts/schedules.md).

Function systems look similar to Bevy's but are narrower. They take component
references and/or resources and commands; they operate on matching component
values and cannot request a filtered query or inspect arbitrary entity data. A
query belongs inside a custom `System` with a manually declared
`ComponentAccess`. That access set is what enables conflict batching, so it
must list every component and resource the system touches. There is no
function-signature inference of query access.

A custom `System` receives `&World` and `&mut Commands`. Direct query writes
change values immediately; commands apply after the schedule. Bevy's system
parameter inference for `Query`, `Local`, and command helpers does not exist
here. The trade-off is an explicit struct and access declaration.

## Queries and identity

Ignit queries support `Read<T>`, `Write<T>`, `With<T>`, `Without<T>`, and
tuples of filters. They do not yield `Entity` in the item. There is no
`Entity` query data, no `Option<&T>` matching, and no change-detection filter
such as `Changed<T>` or `Added<T>`. To target a known entity, store its handle
and use its component store or queue changes through `Commands`; to track
changes, keep the previous value or attach a dirty marker yourself.

Query writes are immediate, while spawning and structural changes still go
through `Commands`. Entities created by a command buffer are placeholders until
flush; unlike Bevy's entity commands, there is no later command API that accepts
the placeholder after the buffer has been applied. Spawn long-lived entities in
setup when a system needs to keep their real handle.

## Events and resources

Resources behave similarly to Bevy's: one value per type, `Res`/`ResMut` in
function systems, and `get_resource`/`get_resource_mut` on the world. Resource
changes are immediate data changes, not deferred commands.

Events are a resource containing a queue. `ResMut<Events<T>>` sends;
`Res<Events<T>>` reads without consuming. A user-owned queue must be cleared
after all readers or drained by a single consumer; it is not automatically
rotated. Ignit's physics, UI, and audio modules own their event queues and
republish them each frame. Gameplay should read those without clearing them.

## Features without an Ignit equivalent today

The current ECS does not provide:

- observers or hooks;
- states and state-transition schedules;
- relations with components on both sides or automatic cleanup;
- required components;
- change detection or `Ref` parameters;
- derive macros for components, bundles, or resources;
- reflection or Bevy-style scene serialization.

Use plain components, resources, marker flags, explicit cleanup systems, and
events for these patterns. Procedural scene and UI documents cover data-driven
authored content, but they are not a general reflected ECS scene format.

Parent/child data exists as `Parent` and `Children`, but it is not a generic
relation system and does not propagate transforms or automatically clean up
relations. Physics and rendering have explicit ownership rules: dynamic bodies
own their poses, and 3D models are moved through `ModelInstances`.
