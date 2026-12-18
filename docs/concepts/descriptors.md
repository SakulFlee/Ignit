# Descriptors and realization

Ignit keeps gameplay and engine data separate from GPU resources. You describe
what you want with **descriptors** — plain Rust values stored as ECS components
or resources. A **realization** system turns those descriptors into the actual
engine resources (GPU buffers, textures, pipelines, caches) when the runtime
needs them.

You rarely create a `wgpu` resource yourself. You attach a descriptor, and the
engine works out when and how to realize it.

## The flow

```mermaid
flowchart LR
    A["You write a descriptor<br/>(component or resource)"] --> B["Mark it dirty<br/>(e.g. ModelDirty)"]
    B --> C["Realization system<br/>reads descriptors"]
    C --> D["Validate + key descriptor"]
    D --> E["Shared cache<br/>reuse if key matches"]
    E --> F["GPU resource(s)<br/>mesh, material, camera buffer, environment"]
    F --> G["Renderer draws realized state"]
    E -. "evicted when unused" .-> H["Cache releases GPU data"]
```

1. **Declare intent.** Attach a descriptor such as `CameraDescriptor`,
   `ModelDescriptor`, or `LightDescriptor`, or replace
   `EnvironmentDescriptorResource`. This is ordinary ECS data and costs no GPU
   work by itself.
2. **Mark dirty.** New entities are generally realized before their first
   visible frame. After changing a descriptor or transform, set the matching
   dirty flag so the realization system knows to look again:
   `CameraDirty`, `ModelDirty`, `LightDirty`.
3. **Realize.** Realization systems run as part of the frame preparation before
   rendering. They read the current ECS state, validate the descriptor, and
   produce or update the engine-side resource.
4. **Cache and reuse.** Mesh, material, and descriptor caches are keyed by the
   descriptor and shared across entities. Two entities using the same mesh and
   material do not upload it twice. Unused entries are evicted; their GPU
   resources go with them.
5. **Render.** Renderers read realized state and never the descriptor directly.

## The main descriptors

| You write | As | Dirty flag / trigger | Realized into |
|-----------|----|----------------------|---------------|
| `CameraDescriptor` | component, selected by `ActiveCamera` | `CameraDirty` | Camera matrices and projection buffers |
| `ModelDescriptor` + `ModelInstances` | components | `ModelDirty` | Meshes, materials, pipelines, and model instance data |
| `LightDescriptor` | component | `LightDirty` | Light buffer slots and shadow invalidation |
| `WorldEnvironmentDescriptor` | `EnvironmentDescriptorResource` | replacing the resource | Skybox, irradiance/specular environment maps, BRDF lookups |

Realization is **when needed**, not on every write. A descriptor sitting in the
world that no active view uses does not force GPU work. When a feature is
disabled or an asset is invalid, realization produces a safe state or fallback
where the engine supports one; for example, a block-compressed texture whose
format the adapter cannot sample is replaced by a neutral texture, and the
model still renders.

## Things that are not descriptors

Some data is deliberately direct:

- **Transforms for 3D models** are stored in `ModelInstances`, not read from
  `Position` on the entity. Add one instance per rendered mesh transform, set
  the selected instance, and mark `ModelDirty` when it changes. Physics does
  exactly this when it moves a body.
- **2D drawing** consumes `Shape2D` and `Transform2D` directly through the 2D
  renderer path rather than the 3D descriptor cache.
- **UI** has its own retained node tree and layout phase; the UI renderer turns
  the resulting draw list into GPU batches.

## Changing something at runtime

Mutate the descriptor or the data it points at, then set the dirty flag. For
example, moving a 3D model means changing its `ModelInstances` entry and
setting `ModelDirty(true)`. Changing a live render setting such as
anti-aliasing or exposure means writing the `RenderSettings` resource; the
runtime applies it on the next redraw without rebuilding the world.

Because descriptors and their realizations are separate, systems can change
intent as often as they like and the GPU side follows the current state. A
system that wants to skip work when nothing changed can compare descriptor keys
or check the dirty flag.

## Where to go deeper

- [Rendering overview](../rendering/README.md) for the descriptor fields and
  live `RenderSettings`.
- [Reflections](../rendering/reflections.md) and
  [Clouds](../rendering/clouds.md) for examples of features that add renderer
  resources and re-realize on settings changes.
- [Compressed textures](../rendering/compressed-textures.md) for cache-keying and
  adapter fallback details.
- [Core, modules, and replaceable backends](architecture.md) for how external
  crates use descriptors as their contract with the ECS.
