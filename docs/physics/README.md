# Physics overview

Physics is opt-in per backend: enable `physics2d`, `physics3d`, or both on the
`ignit` facade, and register the matching module. Neither Rapier backend is
compiled unless you ask for it.

```toml
[dependencies]
ignit = { version = "1.9", features = ["physics3d"] }
```

```rust,no_run
# extern crate ignit;
# use ignit::app::{App, AppSettings, Module};
# use ignit::physics_3d::PhysicsModule3D;
# struct MyGame;
# impl Module for MyGame {
#     fn setup(
#         &self,
#         _ecs: &mut ignit::ecs::World,
#         _device: &ignit::wgpu::Device,
#         _queue: &ignit::wgpu::Queue,
#     ) -> Vec<Box<dyn ignit::ecs::System>> {
#         vec![]
#     }
# }
# let event_loop = ignit::winit::event_loop::EventLoop::builder()
#     .build()
#     .expect("event loop");
# let settings = AppSettings::default();
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(MyGame)
    .liftoff(event_loop, settings)
    .expect("run");
```

Register physics before gameplay that writes intent for it. The backend runs
one ordered pass per frame: register → prepare → step → publish events →
writeback.

For the complete setup and intent pattern, see
[Add physics to an object](../cookbook/add-physics.md).

Physics is also a worked example of the engine's modular design: game-facing
types and a data contract live in `ignit_physics`, while the Rapier bridge lives
in `ignit_physics_2d` / `ignit_physics_3d`. See
[Core, modules, and replaceable backends](../concepts/architecture.md) and
[Replacing a subsystem backend](../extending/replacing-a-backend.md).

## Conventions

- Both worlds use **metres** and **+Y up**. The 2D world uses the same axes as
  the 3D world, not screen space; UI stays +Y down. Convert the cursor with
  `UpdateCursorWorld2DSystem`.
- 2D also stores `pixels_per_meter` (default `100`) for games that think in
  pixels. Use `world_to_screen` and `screen_to_world` instead of flipping axes
  by hand.
- Rapier types never leave the backend crates. Gameplay uses engine components,
  poses, filters, events, and entity-returning queries.

## Intent, not position

Gameplay writes **intent**; physics owns the confirmed pose. Do not write a
dynamic body's transform directly.

| Intent | Effect |
|--------|--------|
| `TeleportRequest2D` / `TeleportRequest3D` | Move a body immediately; consumed by the next pass |
| `KinematicTarget2D` / `KinematicTarget3D` | Move a kinematic body toward a target |
| `Velocity2D` / `Velocity3D` | Set linear and angular velocity |
| `CharacterController2D` / `CharacterController3D` | Desired walk velocity and jump settings |
| `JumpRequest2D` / `JumpRequest3D` | Request a jump; consumed by the next simulated step |

After stepping, physics writes the confirmed pose history to
`PhysicsPose2DComponent` / `PhysicsPose3DComponent` and the interpolated pose to
`Transform2D` (2D) or `Position`/`Rotation` (3D) for rendering. Requests are
consumed, so a teleport or jump cannot replay on the next frame.

In 3D, models render from `ModelInstances`. The physics system updates the
selected instance (the lowest ULID by default, or `ModelInstanceSelector3D`)
and sets `ModelDirty` only when the pose changed. Realization then updates the
GPU instance.

## Bodies and colliders

| 2D | 3D |
|----|----|
| `RigidBody2D` (`dynamic`, `fixed`, `kinematic`) | `RigidBody3D` |
| `Collider2D` + `ignit_2d::ColliderShape` | `Collider3D` + `ColliderShape3D` |
| Collider friction/restitution builders | `PhysicsMaterial3D` |
| `CharacterController2D` + `CharacterState2D` | `CharacterController3D` + `CharacterState3D` |

A collider can be explicit or derived from the rendered shape helper, so the
visual and physical shapes stay aligned. Colliders enable every Rapier collision
type so fixed sensors still see kinematic characters.

```rust
# extern crate ignit;
# use ignit::cgmath::Vector2;
# use ignit::ecs::World;
# use ignit::ecs_bridge::{Shape2D, Transform2D};
# use ignit::physics_2d::{Collider2D, RigidBody2D};
# use ignit::twod::ColliderShape;
# let mut world = World::new();
# let position = Vector2::new(0.0, 1.0);
# let size = Vector2::new(1.0, 1.0);
# let color = [0.8, 0.3, 0.2, 1.0];
# let half_extents = Vector2::new(0.5, 0.5);
let entity = world.spawn_entity();
world.attach_component(&entity, Transform2D::from_translation(position)).expect("valid entity");
world.attach_component(&entity, Shape2D::quad(size, color)).expect("valid entity");
world.attach_component(&entity, RigidBody2D::dynamic()).expect("valid entity");
world.attach_component(
    &entity,
    Collider2D::new(ColliderShape::Cuboid { half_extents })
        .with_restitution(0.4)
        .with_friction(0.6),
).expect("valid entity");
```

## Events, queries, and characters

Collision start/stop events are always published as `Events<CollisionEvent2D>`
or `Events<CollisionEvent3D>`. Contact-force events are opt-in per collider and
arrive as `ContactEvent2D` / `ContactEvent3D`.

`PhysicsWorld2D` and `PhysicsWorld3D` expose `cast_ray`, `cast_shape`,
`project_point`, and shape/point intersection queries. Results are ECS entities,
never Rapier handles. Characters need a kinematic body and a collider; gravity
and jumps add a separate vertical component, and the controller moves before
the solver so it can push dynamic bodies.

## Debugging and diagnostics

- `PhysicsDebug2D` draws through `Renderer2D`; `PhysicsDebug3D` contributes lines
  to `DebugModule` through `DebugLineSegments`. Both are opt-in modules.
- Their master switches and category toggles live in Quick Settings (physical
  backquote or controller `L1+R1`) and the debug UI Rendering panel. Physics
  overlays have their own switch and render even while the generic debug overlay
  is off.
- `PhysicsDiagnostics2D` / `PhysicsDiagnostics3D` publish body counts, substep
  counts, phase timings, Rapier stage timings, and timing history. The debug
  UI's Performance panel shows a separate Physics section with per-metric rows
  and graphs.

## Deep dives

- [2D physics](2d.md) — components, units, queries, debug overlay, performance,
  and the `minimal-2d` reference.
- [3D physics](3d.md) — components, characters, scene and glTF imports, audio
  occlusion, and the all-in-one physics room.
- [glTF physics and VRM spring bones](gltf-and-vrm.md) — extension mapping and
  secondary-motion math.
- [Design notes](decisions.md) — determinism, scope, features, and deferred
  work.
- [Platforms and release](platforms.md) — target support and publish order.

## Examples

`Examples/all-in-one` is the 3D reference, with a walkable gallery and a physics
room that resets on a timer. It also ships `Assets/Scenes/physics_2d.ron`, a
loadable 2D physics scene with stacking crates, bouncing balls, a shelf, a
kinematic character, and a sensor trigger that can be opened in the editor.
`Examples/minimal-2d` is a minimal static 2D shapes example loaded from
`Assets/Scenes/minimal_2d.ron`.
