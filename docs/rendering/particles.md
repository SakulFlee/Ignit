# Particles

Ignit ships a CPU-simulated particle system whose render path is already shaped
like a GPU backend: the CPU packs live particles into the canonical
`ParticleInstance` stream, uploads it to a vertex/storage buffer, and the 3D and
2D renderers draw that same buffer without knowing which backend produced it.

| Piece | Location |
|-------|----------|
| Effect descriptors and curves | `Crates/particles/src/effect.rs`, `curve.rs` |
| ECS emitter component | `Crates/particles/src/component.rs` |
| CPU simulation and packing | `Crates/particles/src/sim.rs` |
| Module, system, and 2D layer | `Crates/particles/src/system.rs` |
| 3D/2D particle pipelines | `Crates/renderer/src/particles.rs` |

## Getting started

Add `ParticleModule` after gameplay and physics modules, then spawn an emitter
with a position and rotation:

```rust
use std::sync::Arc;
use ignit::cgmath::Vector3;
use ignit::ecs_bridge::{Position, Rotation};
use ignit::particles::{EmitterShape, ParticleEffect, ParticleEmitter, ParticleModule};

let effect = ParticleEffect::with_capacity(2048).with_shape(EmitterShape::Sphere { radius: 0.2 });
let emitter = ParticleEmitter::new(Arc::new(effect));

// In a module setup:
ecs.spawn_bundle((Position::default(), Rotation::identity(), emitter));
```

The effect descriptor covers continuous rates, timed bursts, delays and looping
cycles, point/sphere/circle/edge/box/cone spawn volumes, lifetime/speed/size/
rotation ranges, directional velocity cones, size curves, color gradients,
texture-atlas animation, gravity, wind, drag, turbulence, attractors, analytic
plane/sphere/box colliders, and particle materials. `ParticleEvent::Died` and
`ParticleEvent::Collided` are published through ECS `Events`.

Materials support alpha, additive, premultiplied, and alpha-mask blending, with
optional simple diffuse lighting from the scene light buffer. Billboard modes
are camera-facing, Y-axis, fixed, and velocity-stretched. Atlas sub-rects and all
orientation math are baked into each instance, so the shader stays independent
of the simulation backend.

## 3D and 2D

3D effects render inside the 3D scene graph after transparent models and before
reflections/clouds/post-processing, so they respect the HDR target, depth buffer,
tonemapping, anti-aliasing, and docked scene viewport.

2D effects use the same simulation and set `ParticleDimension::Scene2D` on the
effect. They render through `RenderLayer::World2D` using `Camera2D`, with
`sort_order` plus particle depth controlling batch order. Register
`ParticleModule` after `Scene2DModule` so 2D particles draw over the 2D world.

## CPU simulation and the compute seam

`ParticleSimulationMode` mirrors the animation system's `SkinningMode`:

- `Auto` picks a supported backend. Today this resolves to CPU.
- `Cpu` simulates in Rust with parallel per-emitter jobs and uploads packed
  instances.
- `Compute` is reserved for the future compute backend and currently falls back
  to CPU.

Both backends are intended to write the same `ParticleInstance` buffer layout
and render through the same pipelines. Effects avoid backend-specific state:
curves and gradients are descriptor data, spawn randomness is derived from the
effect seed and spawn counter, and capabilities are explicit so an effect that
needs a CPU-only feature can fall back instead of diverging silently.

## Collisions and physics bridges

Built-in analytic colliders are independent of the physics crates. For arbitrary
physics-world queries, implement `ParticleCollisionProvider` and insert a
`ParticleCollisionWorld` resource. The provider receives particle ray queries
and returns point, normal, and distance; Rapier types never enter the particle
crate.

## Current limits

- The compute simulation backend is not implemented yet; `Compute` deliberately
  falls back to CPU.
- Soft depth particles and particle shadows are not implemented.
- Collision queries through a `ParticleCollisionProvider` run on the CPU
  simulation path. Physics-backend adapters can implement the provider trait
  without changing the particle API.
- Effects are authored in code; serialization and editor fields are follow-up
  work.
