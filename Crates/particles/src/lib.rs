//! CPU-simulated particle systems with a GPU-ready canonical instance stream.
//!
//! The ECS-facing API is [`ParticleEmitter`] plus [`ParticleEffect`].
//! [`ParticleModule`] registers the simulation system and the 2D particle
//! renderer layer. The CPU backend packs live particles into
//! [`ParticleInstance`] records and uploads
//! them to the canonical vertex/storage buffer consumed by both the 3D scene
//! renderer and the 2D world overlay.
//!
//! [`ParticleSimulationMode`] mirrors the animation system's skinning mode:
//! `Auto`, `Cpu`, and `Compute`. The compute backend is not implemented yet;
//! `Auto` and `Compute` currently resolve to CPU while preserving the same
//! buffers, materials, and render path for a later backend.
//!
//! ```
//! use std::sync::Arc;
//! use cgmath::Vector3;
//! use ignit_particles::{EmitterShape, ParticleEffect, ParticleEmitter};
//!
//! let effect = ParticleEffect::with_capacity(1024)
//!     .with_shape(EmitterShape::Sphere { radius: 0.25 })
//!     .with_billboard(ignit_particles::ParticleBillboardMode::CameraFacing);
//! let emitter = ParticleEmitter::new(Arc::new(effect));
//! assert!(emitter.playing);
//! let _ = Vector3::new(0.0, 1.0, 0.0);
//! ```

mod component;
mod curve;
mod effect;
mod sim;
mod system;

pub use component::{ParticleEmitter, ParticleEvent};
pub use curve::{ColorGradient, ColorStop, Curve, CurvePoint, FloatRange};
pub use effect::{
    EmitterShape, ParticleAtlas, ParticleAttractor, ParticleBillboardMode, ParticleBurst,
    ParticleCollider, ParticleCollisionHit, ParticleCollisionProvider, ParticleCollisionWorld,
    ParticleDimension, ParticleEffect, ParticleEffectMaterial, ParticleEmission,
    ParticleSimulationMode, ParticleSpace, additive_material,
};
pub use ignit_renderer::{
    ParticleBatch, ParticleBlendMode, ParticleInstance, ParticleMaterial, ParticleRenderList,
    ParticleRenderTarget,
};
pub use system::{ParticleModule, ParticleSimulationSystem};
