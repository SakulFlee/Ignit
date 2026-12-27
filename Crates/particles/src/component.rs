//! ECS components and events for particle systems.

use std::sync::Arc;

use ignit_ecs::Entity;

use crate::effect::{ParticleEffect, ParticleSimulationMode};

/// An ECS particle emitter.
///
/// Attach this component together with a [`Position`](ignit_ecs_bridge::Position)
/// and [`Rotation`](ignit_ecs_bridge::Rotation) for 3D effects, or a
/// [`Transform2D`](ignit_ecs_bridge::Transform2D) for 2D effects.
#[derive(Debug, Clone)]
pub struct ParticleEmitter {
    /// Effect descriptor simulated by this emitter.
    pub effect: Arc<ParticleEffect>,
    /// Whether playback is advancing.
    pub playing: bool,
    /// Requested simulation backend. `Auto` currently resolves to CPU.
    pub mode: ParticleSimulationMode,
    /// Multiplier applied to continuous emission and burst counts.
    pub rate_scale: f32,
    /// Multiplier applied to initial speed.
    pub speed_scale: f32,
    /// Multiplier applied to particle size.
    pub size_scale: f32,
    /// Set to restart playback on the next simulation step.
    pub restart_requested: bool,
}

impl ParticleEmitter {
    /// Creates a playing emitter for `effect`.
    pub fn new(effect: Arc<ParticleEffect>) -> Self {
        Self {
            effect,
            playing: true,
            mode: ParticleSimulationMode::Auto,
            rate_scale: 1.0,
            speed_scale: 1.0,
            size_scale: 1.0,
            restart_requested: false,
        }
    }

    /// Sets the simulation backend mode.
    pub fn with_mode(mut self, mode: ParticleSimulationMode) -> Self {
        self.mode = mode;
        self
    }

    /// Marks the emitter for restart on the next simulation step.
    pub fn restart(&mut self) {
        self.restart_requested = true;
    }

    /// Pauses or resumes playback.
    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// Sets a linear multiplier for emission.
    pub fn with_rate_scale(mut self, scale: f32) -> Self {
        self.rate_scale = scale.max(0.0);
        self
    }
}

/// Events emitted by particle simulation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleEvent {
    /// A particle reached the end of its lifetime or was recycled.
    Died {
        /// Emitter entity that owned the particle.
        emitter: Entity,
        /// World-space position at death.
        position: [f32; 3],
    },
    /// A particle hit a built-in or external collider.
    Collided {
        /// Emitter entity that owned the particle.
        emitter: Entity,
        /// World-space impact position.
        position: [f32; 3],
        /// World-space surface normal.
        normal: [f32; 3],
    },
}

/// Per-emitter CPU simulation state and realized GPU buffer.
///
/// This component is attached automatically by the particle system and is not
/// meant to be authored directly.
#[derive(Debug, Default)]
pub(crate) struct ParticleRuntime {
    pub(crate) state: crate::sim::SimState,
    pub(crate) buffer: Option<Arc<wgpu::Buffer>>,
    pub(crate) buffer_capacity: u32,
}
