# glTF physics and VRM spring bones

This page records how the physics component model maps onto glTF physics
extensions and VRM spring bones, and where the boundary between rigid-body
physics and secondary motion sits.

## glTF physics fields

| glTF field | Engine representation |
|------------|-----------------------|
| `motion` (static / dynamic / kinematic) | `RigidBody3D::fixed` / `dynamic` / `kinematic` |
| collider type and size | `ColliderShape3D::Cuboid` / `Ball` / `Capsule` / `ConvexPolygon` |
| collider offset | `Collider3D::offset` |
| trigger | `Collider3D::sensor` |
| material friction / restitution | `Collider3D::friction` / `restitution` |
| material density | `Collider3D::density` |
| material combine rules | `Collider3D::friction_combine` / `restitution_combine` (`CombineRule3D`) |
| collision filters / groups | `Collider3D::layers` (`CollisionLayers`) |
| joint | not implemented in v1.8 (see #1507) |

`PhysicsMaterial3D` bundles the material fields and
`Collider3D::with_material` applies them in one call. The fields stay on
`Collider3D` so existing builders and ECS snapshots keep working.

## VRM spring bones

VRM spring bones are **secondary-motion chains**, not rigid bodies. They must
not be spawned as Rapier bodies: a chain is driven by an animated anchor, lags
behind with gravity and stiffness, and collides with simple sphere/capsule
proxies.

`ignit_physics::spring_bone` provides the reusable math:

- `SpringBoneChain` — joints with rest positions, gravity, stiffness, drag, and
  a per-joint collision radius.
- `SpringBoneCollider` — a sphere or capsule.
- `SpringBoneChain::step` — Verlet integration, length constraints, and
  collider response with no Rapier dependency.

The full VRM runtime (loading `.vrm`, mapping humanoid bones, and driving the
chains from animation) is tracked by #1366. This crate only owns the simulation
math and deterministic tests.

## Reusing colliders for spring bones

The same `ColliderShape3D::Ball` and `Capsule` vocabulary backs both Rapier
colliders and `SpringBoneCollider`, so an importer can build one description and
feed either path. `CollisionLayers` stays on the ECS collider; spring-bone
colliders are plain geometry and do not participate in Rapier's broad phase.

## Tests

`Crates/physics/src/spring_bone.rs` covers gravity, stiffness, drag, sphere and
capsule response, root anchoring, and invalid timesteps. The tests use synthetic
positions only and do not require a VRM file; real fixtures can be added by
constructing chains from imported joint transforms.
