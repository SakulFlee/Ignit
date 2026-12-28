//! Particle effect descriptors and backend-neutral collision hooks.

use std::fmt;
use std::sync::Arc;

use cgmath::Vector3;
use ignit_renderer::{ParticleBlendMode, ParticleMaterial};

use crate::curve::{ColorGradient, Curve, FloatRange};

/// Selects the simulation backend for an emitter.
///
/// `Auto` currently resolves to [`Self::Cpu`] because this crate only ships
/// the CPU backend. The API is already shared with a future compute backend;
/// `Compute` falls back to CPU when that backend is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleSimulationMode {
    /// Use compute when available and supported, otherwise CPU.
    #[default]
    Auto,
    /// Simulate on the CPU and upload the canonical GPU instance stream.
    Cpu,
    /// Simulate in a compute shader when available; currently falls back to CPU.
    Compute,
}

impl ParticleSimulationMode {
    /// Every simulation mode, in display order.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Cpu, Self::Compute];

    /// Human-readable label for UI and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Cpu => "CPU",
            Self::Compute => "Compute",
        }
    }

    /// Resolves the mode to the backend that will actually run.
    ///
    /// This always returns [`Self::Cpu`] until the compute backend lands.
    pub fn resolve(self) -> Self {
        Self::Cpu
    }
}

/// Coordinate space used by a particle effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleSpace {
    /// Particles live directly in world coordinates.
    #[default]
    World,
    /// Particles are simulated relative to the emitter and follow its transform
    /// when rendered.
    Local,
}

/// Which render path consumes an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleDimension {
    /// Main 3D scene renderer.
    #[default]
    Scene3D,
    /// World-2D overlay renderer.
    Scene2D,
}

/// How a particle quad is oriented relative to the camera or its velocity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParticleBillboardMode {
    /// Face the camera in both axes.
    #[default]
    CameraFacing,
    /// Rotate around world Y and stay upright.
    YAxis,
    /// Keep the quad in its fixed local XY plane.
    Fixed,
    /// Stretch the quad along its velocity.
    Stretched,
}

/// A textured particle quad material.
///
/// This is the renderer's [`ParticleMaterial`], re-exported so effects expose
/// one material description across CPU and future compute backends.
pub type ParticleEffectMaterial = ParticleMaterial;

/// Continuous and burst emission settings.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEmission {
    /// Continuous particles emitted per second.
    pub rate: f32,
    /// One-shot bursts fired at the given cycle times.
    pub bursts: Vec<ParticleBurst>,
    /// Optional emission cycle duration. `None` emits indefinitely.
    pub duration: Option<f32>,
    /// Whether the emission cycle loops when `duration` is set.
    pub looping: bool,
    /// Delay before emission starts.
    pub start_delay: f32,
}

impl Default for ParticleEmission {
    fn default() -> Self {
        Self {
            rate: 64.0,
            bursts: Vec::new(),
            duration: None,
            looping: true,
            start_delay: 0.0,
        }
    }
}

/// A burst of particles at one emission-cycle time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleBurst {
    /// Time within the emission cycle, in seconds.
    pub time: f32,
    /// Number of particles to spawn.
    pub count: u32,
}

/// The spawn volume of an emitter in emitter-local coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum EmitterShape {
    /// All particles spawn at the emitter origin.
    #[default]
    Point,
    /// Uniform random point inside a sphere.
    Sphere {
        /// Sphere radius.
        radius: f32,
    },
    /// Random point on a disc in the local XY plane.
    Circle {
        /// Disc radius.
        radius: f32,
    },
    /// Random point on a line segment along local X.
    Edge {
        /// Half-length of the segment.
        half_length: f32,
    },
    /// Uniform random point inside an axis-aligned box.
    Box {
        /// Half extents on each axis.
        half_extents: Vector3<f32>,
    },
    /// Random point on a disc at the base of a local +Y cone.
    Cone {
        /// Base disc radius.
        radius: f32,
    },
}

/// Texture-atlas animation settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParticleAtlas {
    /// Number of columns in the atlas grid.
    pub columns: u32,
    /// Number of rows in the atlas grid.
    pub rows: u32,
    /// First frame index.
    pub frame_start: u32,
    /// Number of frames in the animation.
    pub frame_count: u32,
    /// Whether the animation loops over the particle lifetime.
    pub looping: bool,
}

impl Default for ParticleAtlas {
    fn default() -> Self {
        Self {
            columns: 1,
            rows: 1,
            frame_start: 0,
            frame_count: 1,
            looping: true,
        }
    }
}

/// A force field that pulls particles toward a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleAttractor {
    /// World-space or emitter-local position, depending on effect space.
    pub position: Vector3<f32>,
    /// Pull strength.
    pub strength: f32,
    /// Maximum influence radius; zero means unlimited.
    pub max_range: f32,
}

/// A simple analytic collider resolved by the CPU simulation backend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleCollider {
    /// Infinite plane with a unit normal orientation.
    Plane {
        /// A point on the plane.
        point: Vector3<f32>,
        /// Plane normal.
        normal: Vector3<f32>,
        /// Bounce factor `0..=1`.
        restitution: f32,
        /// Tangential velocity damping `0..=1`.
        friction: f32,
    },
    /// Sphere collider.
    Sphere {
        /// Sphere center.
        center: Vector3<f32>,
        /// Sphere radius.
        radius: f32,
        /// Bounce factor `0..=1`.
        restitution: f32,
        /// Tangential velocity damping `0..=1`.
        friction: f32,
    },
    /// Axis-aligned box collider.
    Box {
        /// Box center.
        center: Vector3<f32>,
        /// Box half extents.
        half_extents: Vector3<f32>,
        /// Bounce factor `0..=1`.
        restitution: f32,
        /// Tangential velocity damping `0..=1`.
        friction: f32,
    },
}

/// A backend-neutral ray query result returned by [`ParticleCollisionProvider`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleCollisionHit {
    /// World-space impact point.
    pub point: Vector3<f32>,
    /// Surface normal at the impact point.
    pub normal: Vector3<f32>,
    /// Distance from the ray origin to the impact point.
    pub distance: f32,
}

/// Optional external collision provider, for example a physics-backend bridge.
///
/// Physics backends stay independent of particles: an application or backend
/// adapter can implement this trait and insert a [`ParticleCollisionWorld`]
/// resource. Built-in analytic colliders in [`ParticleEffect::colliders`]
/// continue to work without a provider.
pub trait ParticleCollisionProvider: Send + Sync {
    /// Casts a ray and returns the closest hit within `max_distance`.
    fn raycast(
        &self,
        origin: Vector3<f32>,
        direction: Vector3<f32>,
        max_distance: f32,
    ) -> Option<ParticleCollisionHit>;
}

/// ECS resource holding an optional external particle collision provider.
pub struct ParticleCollisionWorld {
    /// Installed provider, if any.
    pub provider: Option<Arc<dyn ParticleCollisionProvider>>,
}

impl fmt::Debug for ParticleCollisionWorld {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ParticleCollisionWorld")
            .field("provider", &self.provider.is_some())
            .finish()
    }
}

/// Complete description of a particle effect.
///
/// Cloning an effect is cheap enough to share through an `Arc` in
/// [`ParticleEmitter`](crate::ParticleEmitter). Defaults produce a small,
/// upward-moving, fading white 3D particle stream.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEffect {
    /// Human-readable label used in diagnostics.
    pub label: String,
    /// Maximum live particle count for one emitter.
    pub capacity: u32,
    /// Render material for the particles.
    pub material: ParticleEffectMaterial,
    /// Whether the effect is rendered by the 3D or 2D path.
    pub dimension: ParticleDimension,
    /// Simulation coordinate space.
    pub space: ParticleSpace,
    /// Spawn volume.
    pub shape: EmitterShape,
    /// Continuous and burst emission settings.
    pub emission: ParticleEmission,
    /// Particle lifetime range in seconds.
    pub lifetime: FloatRange,
    /// Initial speed range.
    pub speed: FloatRange,
    /// Initial quad width/height range.
    pub size: FloatRange,
    /// Initial rotation range in radians.
    pub rotation: FloatRange,
    /// Angular velocity range in radians per second.
    pub angular_velocity: FloatRange,
    /// Base spawn velocity direction.
    pub velocity_direction: Vector3<f32>,
    /// Half-angle of the velocity cone in radians.
    pub velocity_spread: f32,
    /// Base spawn color multiplied with the color gradient.
    pub start_color: [f32; 4],
    /// Multiplier curve applied to size over lifetime.
    pub size_over_lifetime: Curve,
    /// Color multiplier gradient over lifetime.
    pub color_over_lifetime: ColorGradient,
    /// Constant acceleration applied to every particle.
    pub acceleration: Vector3<f32>,
    /// Constant wind acceleration, useful for 2D side forces.
    pub wind: Vector3<f32>,
    /// Exponential drag coefficient.
    pub drag: f32,
    /// Strength of deterministic sinusoidal turbulence.
    pub turbulence: f32,
    /// Spatial frequency of the turbulence field.
    pub turbulence_frequency: f32,
    /// Optional point attractor.
    pub attractor: Option<ParticleAttractor>,
    /// Built-in analytic colliders resolved by the CPU backend. Coordinates
    /// follow the effect's simulation space.
    pub colliders: Vec<ParticleCollider>,
    /// Texture atlas animation settings.
    pub atlas: ParticleAtlas,
    /// Billboard orientation mode for 3D effects.
    pub billboard: ParticleBillboardMode,
    /// Multiplier applied to velocity-aligned stretch length.
    pub stretch_scale: f32,
    /// Explicit sorting order added to 2D particle batch depth.
    pub sort_order: f32,
    /// Deterministic seed used for spawn randomness.
    pub seed: u64,
}

impl Default for ParticleEffect {
    fn default() -> Self {
        Self {
            label: "Particle Effect".to_string(),
            capacity: 4096,
            material: ParticleMaterial::default(),
            dimension: ParticleDimension::Scene3D,
            space: ParticleSpace::World,
            shape: EmitterShape::Point,
            emission: ParticleEmission::default(),
            lifetime: FloatRange::new(0.5, 1.5),
            speed: FloatRange::new(1.0, 2.0),
            size: FloatRange::new(0.1, 0.2),
            rotation: FloatRange::constant(0.0),
            angular_velocity: FloatRange::constant(0.0),
            velocity_direction: Vector3::new(0.0, 1.0, 0.0),
            velocity_spread: 0.5,
            start_color: [1.0, 1.0, 1.0, 1.0],
            size_over_lifetime: Curve::constant(1.0),
            color_over_lifetime: ColorGradient::linear([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 0.0]),
            acceleration: Vector3::new(0.0, 0.0, 0.0),
            wind: Vector3::new(0.0, 0.0, 0.0),
            drag: 0.0,
            turbulence: 0.0,
            turbulence_frequency: 1.0,
            attractor: None,
            colliders: Vec::new(),
            atlas: ParticleAtlas::default(),
            billboard: ParticleBillboardMode::CameraFacing,
            stretch_scale: 1.0,
            sort_order: 0.0,
            seed: 0x5EED_1234,
        }
    }
}

impl ParticleEffect {
    /// Creates a default effect with `capacity` particles.
    pub fn with_capacity(capacity: u32) -> Self {
        Self {
            capacity: capacity.max(1),
            ..Self::default()
        }
    }

    /// Sets the effect label.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Sets the render target dimension.
    pub fn with_dimension(mut self, dimension: ParticleDimension) -> Self {
        self.dimension = dimension;
        self
    }

    /// Sets the material.
    pub fn with_material(mut self, material: ParticleMaterial) -> Self {
        self.material = material;
        self
    }

    /// Sets the emission settings.
    pub fn with_emission(mut self, emission: ParticleEmission) -> Self {
        self.emission = emission;
        self
    }

    /// Sets the spawn shape.
    pub fn with_shape(mut self, shape: EmitterShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets the billboard mode.
    pub fn with_billboard(mut self, billboard: ParticleBillboardMode) -> Self {
        self.billboard = billboard;
        self
    }

    /// Adds a built-in collider.
    pub fn with_collider(mut self, collider: ParticleCollider) -> Self {
        self.colliders.push(collider);
        self
    }
}

/// Convenience constructor for a textured additive material.
pub fn additive_material(
    texture: ignit_texture::TextureDescriptor,
    tint: [f32; 4],
) -> ParticleMaterial {
    ParticleMaterial {
        texture,
        blend_mode: ParticleBlendMode::Additive,
        tint,
        lit: false,
    }
}
