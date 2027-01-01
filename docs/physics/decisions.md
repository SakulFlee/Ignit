# Physics decisions and scope

This page records the non-code decisions for v1.8.

## Determinism and serialization

- Rapier runs deterministically for the same binary, platform, input sequence,
  and step order. Cross-platform determinism is **not** guaranteed.
- v1.8 does **not** enable Rapier's enhanced-determinism feature, serde
  snapshots, or replay recording. Physics state is not serialized; ECS
  components are the only persistent description.
- A future deterministic-replay feature should be opt-in, cover the backend
  version and feature flags, and record the fixed-step sequence. Until then,
  do not build netcode or replays on an assumed guarantee.

## Joints, ragdolls, and soft bodies

- v1.8 has **no joints, ragdolls, or soft-body simulation**. The shared event
  handler ignores soft-body tear events and the backend exposes no joint API.
- Joints are the first candidate for v1.9. Ragdolls depend on joints plus the
  animation/skeleton bridge; soft bodies are Sandbox work.
- The collider model already carries the fields a future joint needs (motion,
  collider, sensor, layers, material), so adding joints should not reshape the
  components.

## Default features and binary size

- Neither `physics2d` nor `physics3d` is a default feature. A project that does
  not enable one does not build Rapier.
- Both features can be enabled together for a mixed 2D/3D game.
- Rapier is the dominant size cost. Keep backends opt-in; do not add implicit
  defaults for examples beyond the templates that actually use physics
  (`all-in-one` → 3D + loadable 2D physics scene, `minimal-2d` → no physics).
- Release artifacts report the final binary sizes per target; CI checks the
  feature combinations rather than a fixed byte limit.

## Shared quad/GPU infrastructure

- `Renderer2D` and the UI renderer both batch quads, but their semantics still
  differ: UI has texture pages, scissor stacks, and its own draw-list model;
  world-2D has world-space clipping, z-order, and camera culling.
- v1.8 keeps them separate. Extract a low-level crate only after the
  world-anchored UI question (#1512) is settled and both paths need the same
  texture and clip model. A premature extraction would freeze two different
  vertex/state models together.

## World-anchored UI and 2D world text

Deferred. See [`docs/2d/world-anchored-ui.md`](../2d/world-anchored-ui.md) for
the rationale and the follow-up contract.
