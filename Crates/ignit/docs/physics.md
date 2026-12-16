# Physics

Physics is opt-in per backend. Neither Rapier backend is compiled unless the
game enables it:

```toml
[dependencies]
ignit = { version = "1.7", features = ["physics2d"] } # or "physics3d", or both
```

Register the matching module once. It bootstraps the backend, inserts the world
resource, and owns the ordered physics system:

```text
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(MyGame)
    .liftoff(event_loop, settings)
```

Register physics before the module that writes intent for it. The backend system
runs register → prepare → step → publish events → writeback in one ordered pass.

## Conventions

- Both worlds use **metres** and **+Y up**. The 2D world is the same coordinate
  system as the 3D world, not screen space; UI stays +Y down.
- 2D additionally stores `pixels_per_meter` (default `100`) for games that think
  in pixels. Convert with `world_to_screen` / `screen_to_world` instead of
  flipping axes by hand.
- Rapier types never leave `ignit_physics_2d` and `ignit_physics_3d`. Gameplay
  uses engine components, poses, filters, and entity-returning queries.

## Intent, not position

Gameplay writes **intent**; physics owns the confirmed pose. Do not write a
dynamic body's transform directly.

| Intent | Effect |
|--------|--------|
| `TeleportRequest2D` / `TeleportRequest3D` | move a body immediately, then consume the request |
| `KinematicTarget2D` / `KinematicTarget3D` | move a kinematic body to a target |
| `Velocity2D` / `Velocity3D` | set linear/angular velocity |
| `CharacterController2D` / `CharacterController3D` | desired walk velocity and jump configuration |
| `JumpRequest2D` / `JumpRequest3D` | request a jump; consumed by the character step |

After each step, the backend writes `PhysicsPose2DComponent` /
`PhysicsPose3DComponent` (confirmed pose plus history) and the interpolated pose
back to `Position`/`Rotation` (3D) or `Transform2D` (2D) for rendering. Requests
are consumed, so a teleport or jump cannot replay on the next frame.

3D models move through `ModelInstances`. The physics system writes the selected
instance (lowest ULID by default, or `ModelInstanceSelector3D`) and sets
`ModelDirty` only when the pose changed.

## Bodies and colliders

| 2D | 3D |
|----|----|
| `RigidBody2D` (`dynamic`, `fixed`, `kinematic`) | `RigidBody3D` |
| `Collider2D` + `ignit_2d::ColliderShape` | `Collider3D` + `ColliderShape3D` |
| collider friction/restitution builders | `PhysicsMaterial3D` |
| `CharacterController2D` + `CharacterState2D` | `CharacterController3D` + `CharacterState3D` |

Colliders derive from the rendered shape when you use the shape helpers, so the
visual and physical representations cannot drift. Colliders enable every Rapier
collision type so fixed sensors still see kinematic characters.

```text
// 2D: a dynamic box with a collider derived from the rendered quad.
let entity = world.spawn_entity();
world.attach_component(&entity, Transform2D::from_translation(position)).unwrap();
world.attach_component(&entity, Shape2D::quad(size, color)).unwrap();
world.attach_component(&entity, RigidBody2D::dynamic()).unwrap();
world.attach_component(
    &entity,
    Collider2D::new(ColliderShape::Cuboid { half_extents })
        .with_restitution(0.4)
        .with_friction(0.6),
).unwrap();
```

`Examples/minimal-2d` is the runnable reference: a collapsing tower, bouncing
balls, a sloped shelf, a kinematic character with jump and slope handling, and a
sensor trigger.

## Events and queries

Collision start/stop events are always published as `CollisionEvent2D` /
`CollisionEvent3D` (`phase`, `sensor`, entity pair). Contact-force events are
opt-in per collider and arrive as `ContactEvent3D`.

Ray casts, point projection, and shape/point intersections live on
`PhysicsWorld2D` / `PhysicsWorld3D` (`cast_ray`, `project_point`,
`intersections_with_shape`, `intersections_with_point`) and return ECS entities,
not Rapier handles.

Systems read `Events<CollisionEvent2D>` / `Events<CollisionEvent3D>` like any
other event queue.

## Debug overlays

Both overlays are opt-in modules and draw through the normal engine paths:

- `PhysicsDebug2D` draws colliders, body axes, contacts, and sensors through
  `Renderer2D`. Its master switch and categories live in Quick Settings
  (physical backquote key or controller `L1+R1`) and the debug UI Rendering
  panel.
- `PhysicsDebug3D` contributes line segments to `DebugModule` through
  `DebugLineSegments`. Its master switch and categories live in Quick Settings
  and the debug UI Rendering panel.

`PhysicsDiagnostics2D` and `PhysicsDiagnostics3D` feed the Physics sections of
the debug UI.

## Further reading

- [`docs/physics/2d.md`](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/docs/physics/2d.md)
- [`docs/physics/3d.md`](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/docs/physics/3d.md)
- `Examples/minimal-2d` (2D reference) and `Examples/all-in-one` (walkable 3D
  gallery plus the **Physics** room).
