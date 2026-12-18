# Core, modules, and replaceable backends

Ignit is modular at crate boundaries. A large part of the engine is optional or
replaceable: the engine-facing side is data in the ECS, and a crate bridges that
data to an implementation. This page explains the layering, how a bridge crate
works, and what is realistic to replace.

## Two kinds of modularity

**Modules** are the application-facing plugin unit. Anything implementing
`ignit_app::Module` can add resources and systems to the world and register
overlays. `PhysicsModule3D`, `AudioModule`, `UiRenderModule`, `DebugUiModule`,
and your gameplay module are all modules.

**Replaceable backends** are crate-level implementations behind a data
contract. For physics, `ignit_physics` defines the backend-agnostic types, and
`ignit_physics_2d` / `ignit_physics_3d` bridge those types to Rapier. A
different physics implementation can take the same place without changing game
code. The contract is the stable side; the implementation crate is the swappable
part.

A replacement backend typically ships its own module — one that installs the
replacement's world resource and frame system — but the module trait is not
what makes it replaceable. The ECS-facing contract is.

## The engine-facing contract

The ECS is the integration point. External libraries stay inside their bridge
crate; everything gameplay and other engine crates see is ordinary ECS data:

- **Input descriptors and requests**: components/resources describing what
  gameplay wants, such as `Velocity3D`, `TeleportRequest3D`, or an
  `AudioSource`.
- **Outputs written back**: components, resources, events, and dirty flags that
  the rest of the engine already knows how to consume, such as
  `PhysicsPose3DComponent`, `Events<CollisionEvent3D>`, `ModelDirty`, or
  `AudioPlayback`.
- **A frame contract**: when the backend reads intent, steps, and publishes
  results. Systems run in a defined order, so other systems know what state is
  visible at each point.

Backend implementation types — Rapier handles, Kira tracks, GPU handles from a
third-party renderer — do not leak through the contract.

```mermaid
flowchart LR
    subgraph contract [ECS-facing contract]
        In["<b>Intent</b><br/>components · requests · events"]
        Out["<b>Results</b><br/>poses · events · dirty flags · diagnostics"]
    end

    Game["<b>Gameplay systems</b>"] --> In
    In --> Module["<b>Backend module<br/>+ frame system</b>"]
    Module --> Impl["<b>Implementation crate</b><br/>e.g. Rapier"]
    Impl --> Module
    Module --> Out
    Out --> Consumers["<b>Engine consumers</b><br/>realization · rendering · UI · audio"]
```

## Example: physics

For example, physics is built as a bridge:

1. `ignit_physics` holds shared types only: fixed-step timing, handle
   registries, pose history and ownership, collision layers, event and query
   payloads, diagnostics, debug line data, and spring-bone math. It has no
   Rapier dependency and no engine dependency.
2. `ignit_physics_2d` and `ignit_physics_3d` depend on it and on Rapier. They
   own the game-facing components (`RigidBody3D`, `Collider3D`, `Velocity3D`,
   `CharacterController3D`, …) and the Rapier world inside `PhysicsWorld3D` /
   `PhysicsWorld2D`.
3. `PhysicsModule3D` inserts the world resource, diagnostics, and one ordered
   `PhysicsSystem3D`. Each frame that system runs:

   ```text
   register -> prepare -> step -> publish events -> writeback
   ```

   Register creates Rapier bodies for new entities; prepare applies requests
   (`TeleportRequest3D`, `KinematicTarget3D`, `Velocity3D`); step advances the
   fixed-step simulation; publish turns collisions into ECS events; writeback
   writes confirmed poses to `PhysicsPose3DComponent` and the interpolated pose
   to `Position`/`Rotation`.
4. When writeback moves a model, it updates the selected `ModelInstances` entry
   and sets `ModelDirty`. The normal realization path then updates the GPU-side
   instance — physics does not touch the renderer.

A different physics crate could implement the same ECS-facing components,
events, queries, and module contract, and the rest of the engine would keep
working. In practice you replace it through Cargo (a local path or a fork) and a
local engine build, then point the facade at your crate; see
[Replacing a subsystem backend](../extending/replacing-a-backend.md).

Other parts follow the same shape with varying degrees of separation:

- **Audio** keeps its always-compiled foundation (`AudioBusId`,
  `AudioSettings`, `AudioEvent`, components, diagnostics) in `ignit_audio`; the
  Kira/cpal backend sits behind the `audio` feature and owns the engine, assets,
  module, and system.
- **UI** separates the ECS-native retained core from shaping, rendering, and the
  editor crates; the core never touches `wgpu` or `winit`.
- **Assets and import** put platform I/O in `ignit_file_manager` and the glTF
  importer behind an ECS queue/resource, producing ordinary engine components
  and animation clips.

## What is core, and what is not

```mermaid
flowchart TB
    subgraph app [Your application]
        Gameplay["<b>Gameplay modules</b><br/>your components and systems"]
    end

    Facade["<b>ignit facade</b><br/>re-exports · feature flags"]

    subgraph optional [Optional and feature-gated]
        Physics["<b>Physics backends</b><br/>ignit_physics_2d / 3d"]
        Audio["<b>Audio backend</b><br/>Kira / cpal"]
        Extra["<b>Editor and debug modules</b><br/>add only when needed"]
    end

    subgraph subsystems [Engine subsystems]
        subgraph core [Core foundations]
            ECS["<b>ignit_ecs</b>"]
            Runtime["<b>ignit_app</b><br/>runtime · schedules · realization"]
            Math["<b>math and shared types</b>"]
        end
        Renderer["<b>renderer</b><br/>wgpu · WGSL"]
        UI["<b>UI stack</b>"]
        Importer["<b>importer and assets</b>"]
    end

    Gameplay --> Facade
    Facade --> ECS
    Facade --> Runtime
    Facade --> Renderer
    Facade --> UI
    Facade --> Importer
    Facade -. "physics2d / physics3d" .-> Physics
    Facade -. "audio feature" .-> Audio
    Facade -. "add module" .-> Extra
    Physics --> ECS
    Audio --> ECS
    Extra --> ECS
    UI --> ECS
    Renderer --> Runtime
```

There is no formal trait boundary for every subsystem. Realistically, the
layers are:

| Layer | Examples | How replaceable |
|-------|----------|-----------------|
| **Core foundations** | `ignit_ecs`, app runtime and schedules, math types, `wgpu`/windowing foundation | Load-bearing. Changing these means forking the engine or a substantial rewrite. |
| **Engine subsystems** | renderer, UI, importer, editor, animation | Modular crates with clear data boundaries; can be replaced or omitted with real work, especially where features make them optional. |
| **Optional backends and modules** | physics 2D/3D, audio, debug overlays, editor modules | Designed as bridges; swap the crate/feature or simply do not register the module. |
| **Your application** | gameplay modules, custom components, render layers | Fully yours; the engine treats them like any other module. |

Removing an optional module costs nothing at runtime and often nothing at
compile time when a feature flag gates it (for example, neither Rapier backend
compiles unless `physics2d` or `physics3d` is enabled).

## Limits and practicalities

Replacing a backend is a source-level crate swap, not a runtime plugin system or
a stable ABI:

- Backends are compiled into the application. There is no dynamic loading and no
  hot-swapping at runtime.
- Contracts are Rust types, traits, events, and conventions in this workspace,
  not a frozen binary interface. Not every subsystem has a single backend trait;
  some boundaries are crate separation plus feature selection.
- Replacing a subsystem requires a local checkout or fork and a local build. The
  modularity keeps the change contained, but it is not zero-effort.
- Some APIs name concrete types from the current backends. Expect to adjust
  feature wiring and the facade when substituting a backend.

## Next steps

- [Replacing a subsystem backend](../extending/replacing-a-backend.md) walks
  through the practical checklist using physics as the example.
- [Writing a module](../extending/writing-a-module.md) covers the plugin side.
- [Descriptors and realization](descriptors.md) explains how backend outputs
  reach the renderer.
