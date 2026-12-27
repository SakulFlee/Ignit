# Replacing a subsystem backend

Much of Ignit is modular: the engine exposes data in the ECS, and a crate
bridges that data to an implementation. Physics is the clearest example — the
engine-facing types live in `ignit_physics`, and `ignit_physics_2d` /
`ignit_physics_3d` bridge them to Rapier. You can replace such a backend with
your own implementation, though it currently requires a local engine checkout
or fork and a local build.

This page uses physics as the worked example. The same shape applies to other
backends with crate-level contracts.

## What you are replacing

For physics, the split looks like this:

| Layer | Crate | Role |
|-------|-------|------|
| Backend-agnostic types | `ignit_physics` | Fixed step, handles, pose history, layers, events, queries, diagnostics, debug lines, spring-bone math. No Rapier, no engine runtime. |
| Bridge backend | `ignit_physics_2d` / `ignit_physics_3d` | Game-facing components, the world resource, frame system, Rapier translation, queries, events, debug snapshots. |
| Facade | `ignit` | Re-exports the backend behind `physics2d` / `physics3d` features. |

The rest of the engine never imports Rapier. It knows the ECS-facing
components, resources, events, and dirty flags. That data is the contract.

## The contract your backend must honour

1. **Game-facing components and resources.** The components users write
   (`RigidBody3D`, `Collider3D`, `Velocity3D`, requests, character controller)
   and read (`PhysicsPose3DComponent`, `CharacterState3D`, events, diagnostics)
   must keep their meaning. Existing gameplay and examples should compile and
   behave the same.
2. **The frame contract.** Install a module that inserts your world and your
   ordered frame system. Each frame: register new bodies, apply intent, step with
   the fixed-step clock, publish events, then write back confirmed and
   interpolated poses. Keeping these phases distinct matters because other
   systems observe the world between them.
3. **Writeback into engine data.** For 3D, write the selected `ModelInstances`
   entry and set `ModelDirty` when it changes; realization then updates the GPU
   instance. Write poses back to `Position`/`Rotation` (3D) or `Transform2D`
   (2D). Physics must not touch rendering resources directly.
4. **Events and queries in ECS terms.** Publish collision/contact events into
   `Events<...>` with entity pairs, and return entities from ray/shape queries.
   Never expose backend handles through the public API.
5. **Pose ownership.** Gameplay writes intent, not dynamic transforms. Consume
   requests (`TeleportRequest`, `JumpRequest`) so they cannot replay.
6. **Respect shared conventions.** Metres, +Y up, collision layers, sensor
   support, and kinematic character movement before the solver. Fixed sensors
   must see kinematic characters, which is why the current colliders enable all
   Rapier collision types.

[Core, modules, and replaceable backends](../concepts/architecture.md) explains
the pattern and diagrams the flow. [3D physics](../physics/3d.md) documents the
current backend's component and frame contract in detail as a reference for
parity.

## Practical steps

1. **Work in a local checkout or fork** of the engine. The backend is part of
   the workspace, so a local build is required.
2. **Create or adapt the backend crate** with the same public types and module
   name, or adapt the facade to point at your crate. The current facade re-exports
   `ignit_physics_2d` as `physics_2d` behind the `physics2d` feature and
   `ignit_physics_3d` as `physics_3d` behind `physics3d`; keep those paths usable
   for application code.
3. **Implement the module and system.** `PhysicsModule3D::new()` and
   `PhysicsDebug3D` are the expected entry points; examples use them directly.
4. **Wire features and dependencies.** Replace the backend dependency in
   `Cargo.toml` / the facade as needed and keep optional backends off by
   default, so apps that do not enable physics still compile without your
   backend's dependency.
5. **Verify against the existing contract.** The `minimal-2d` and `all-in-one`
   examples, plus headless tests for queries/events/writeback, are the quickest
   parity check. Run the workspace doc and lint checks too.
6. **Expect to own follow-ups.** Every crate that names the backend's types or
   module (examples, debug UI, physics diagnostics consumers) must agree with
   your replacement.

## Limits and expectations

- This is a **compile-time crate architecture**, not a runtime plugin system or
  a stable ABI. Replacing a backend means a local engine build, not dropping in
  a shared library.
- The contract is Rust types and conventions, not a single trait every backend
  implements. Keep names, component shapes, feature flags, and frame order
  compatible enough that existing code keeps working.
- Not everything is equally replaceable. The ECS, app runtime and schedules,
  math types, and the `wgpu`/windowing foundation are core. Optional modules
  (physics, audio, debug overlays, editors) are the easy cases; engine
  subsystems such as renderer or UI are modular crates but replacing them is a
  larger project.
- If your replacement diverges in public API, coordinate the facade changes;
  documentation and the book should point to the actual crate names you ship.

## Next steps

- [Core, modules, and replaceable backends](../concepts/architecture.md)
- [Descriptors and realization](../concepts/descriptors.md) for why writeback
  marks dirty flags instead of touching renderer resources.
- [Physics overview](../physics/index.html) and
  [3D physics](../physics/3d.md) for the current contract.
