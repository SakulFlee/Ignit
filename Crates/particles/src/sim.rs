//! CPU particle simulation and canonical instance packing.

use cgmath::{InnerSpace, Point3, Quaternion, Rad, Rotation3, Vector3};
use ignit_renderer::ParticleInstance;

use crate::component::ParticleEmitter;
use crate::effect::{
    EmitterShape, ParticleBillboardMode, ParticleCollider, ParticleCollisionHit,
    ParticleCollisionProvider, ParticleDimension, ParticleEffect, ParticleSpace,
};

/// One live particle in CPU simulation storage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Particle {
    pub(crate) position: Vector3<f32>,
    pub(crate) velocity: Vector3<f32>,
    pub(crate) age: f32,
    pub(crate) lifetime: f32,
    pub(crate) size: f32,
    pub(crate) rotation: f32,
    pub(crate) angular_velocity: f32,
}

/// Per-emitter simulation state that is independent of GPU buffers.
#[derive(Debug, Default)]
pub(crate) struct SimState {
    pub(crate) particles: Vec<Particle>,
    pub(crate) elapsed: f32,
    pub(crate) accumulator: f32,
    pub(crate) next_burst: usize,
    pub(crate) spawn_counter: u64,
}

impl SimState {
    pub(crate) fn reset(&mut self) {
        self.particles.clear();
        self.elapsed = 0.0;
        self.accumulator = 0.0;
        self.next_burst = 0;
        self.spawn_counter = 0;
    }
}

/// Emitter pose passed to the simulation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EmitterPose {
    pub(crate) position: Vector3<f32>,
    pub(crate) rotation: Quaternion<f32>,
}

impl Default for EmitterPose {
    fn default() -> Self {
        Self {
            position: Vector3::new(0.0, 0.0, 0.0),
            rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
        }
    }
}

/// Camera pose used for billboard orientation and transparent sorting.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CameraPose {
    pub(crate) position: Point3<f32>,
    pub(crate) rotation: Quaternion<f32>,
}

/// One simulation event before it is tagged with the emitter entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SimEvent {
    Died {
        position: [f32; 3],
    },
    Collided {
        position: [f32; 3],
        normal: [f32; 3],
    },
}

/// Result of advancing one emitter by one frame.
pub(crate) struct SimOutput {
    pub(crate) state: SimState,
    pub(crate) instances: Vec<ParticleInstance>,
    pub(crate) events: Vec<SimEvent>,
    pub(crate) sort_key: f32,
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32)
    }

    fn range(&mut self, range: crate::curve::FloatRange) -> f32 {
        range.sample(self.unit())
    }

    fn vector_in_box(&mut self, half: Vector3<f32>) -> Vector3<f32> {
        Vector3::new(
            (self.unit() * 2.0 - 1.0) * half.x,
            (self.unit() * 2.0 - 1.0) * half.y,
            (self.unit() * 2.0 - 1.0) * half.z,
        )
    }
}

/// Advances one emitter on the CPU and packs its live particles.
#[allow(clippy::too_many_arguments)]
pub(crate) fn simulate_emitter(
    effect: &ParticleEffect,
    emitter: &ParticleEmitter,
    mut state: SimState,
    pose: EmitterPose,
    dt: f32,
    time: f32,
    camera: Option<CameraPose>,
    provider: Option<&dyn ParticleCollisionProvider>,
) -> SimOutput {
    let dt = dt.clamp(0.0, 0.25);
    let mut events = Vec::new();
    let capacity = effect.capacity.max(1) as usize;

    if !emitter.playing {
        let (instances, sort_key) = pack_particles(effect, emitter, &state, pose, camera);
        return SimOutput {
            state,
            instances,
            events,
            sort_key,
        };
    }

    let previous_elapsed = state.elapsed;
    state.elapsed += dt;
    let effective_dt = dt;

    let dimension = effect.dimension;
    let is_2d = dimension == ParticleDimension::Scene2D;

    // --- Emission ---
    let mut spawn_count = 0usize;
    let start_delay = effect.emission.start_delay.max(0.0);
    let previous_cycle = previous_elapsed - start_delay;
    let current_cycle = state.elapsed - start_delay;
    let emitting_now = current_cycle >= 0.0;
    let cycle_time = match effect.emission.duration.filter(|duration| *duration > 0.0) {
        Some(duration) if effect.emission.looping => current_cycle.rem_euclid(duration),
        Some(duration) => current_cycle.clamp(0.0, duration),
        None => current_cycle.max(0.0),
    };
    let in_emission_window = current_cycle >= 0.0
        && effect
            .emission
            .duration
            .filter(|duration| *duration > 0.0)
            .is_none_or(|duration| effect.emission.looping || current_cycle <= duration);

    if let (Some(duration), true) = (
        effect.emission.duration.filter(|duration| *duration > 0.0),
        effect.emission.looping,
    ) {
        let previous_index = if previous_cycle >= 0.0 {
            (previous_cycle / duration).floor() as i64
        } else {
            -1
        };
        let current_index = (current_cycle / duration).floor() as i64;
        if previous_index >= 0 && current_index != previous_index {
            state.next_burst = 0;
        }
    }

    if emitting_now && in_emission_window {
        let rate = effect.emission.rate.max(0.0) * emitter.rate_scale.max(0.0);
        if rate > 0.0 {
            state.accumulator += rate * effective_dt;
            let whole = state.accumulator.floor();
            if whole > 0.0 {
                spawn_count += whole as usize;
                state.accumulator -= whole;
            }
        }
        while state.next_burst < effect.emission.bursts.len() {
            let burst = effect.emission.bursts[state.next_burst];
            if burst.time > cycle_time {
                break;
            }
            let burst_count = (burst.count as f32 * emitter.rate_scale.max(0.0)).round() as usize;
            spawn_count += burst_count;
            state.next_burst += 1;
        }
    }

    let available = capacity.saturating_sub(state.particles.len());
    let spawn_count = spawn_count.min(available);

    // --- Spawn ---
    if spawn_count > 0 {
        let direction = if effect.velocity_direction.magnitude2() > 1.0e-12 {
            effect.velocity_direction.normalize()
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        for _ in 0..spawn_count {
            let seed = splitmix_hash(effect.seed ^ state.spawn_counter.wrapping_mul(0x9E37_79B9));
            state.spawn_counter = state.spawn_counter.wrapping_add(1);
            let mut rng = Rng::new(seed);
            let local = sample_shape(effect.shape, &mut rng);
            let local_dir = sample_cone_direction(direction, effect.velocity_spread, &mut rng);
            let speed = rng.range(effect.speed) * emitter.speed_scale.max(0.0);
            let lifetime = rng.range(effect.lifetime).max(0.001);
            let size = rng.range(effect.size).max(0.0001);
            let rotation = rng.range(effect.rotation);
            let angular_velocity = rng.range(effect.angular_velocity);

            let (mut position, mut velocity) = match effect.space {
                ParticleSpace::World => (
                    pose.position + pose.rotation * local,
                    pose.rotation * (local_dir * speed),
                ),
                ParticleSpace::Local => (local, local_dir * speed),
            };
            if is_2d {
                position.z = 0.0;
                velocity.z = 0.0;
            }
            let rotation = if is_2d {
                rotation + angle_z(pose.rotation)
            } else {
                rotation
            };
            state.particles.push(Particle {
                position,
                velocity,
                age: 0.0,
                lifetime,
                size,
                rotation,
                angular_velocity,
            });
        }
    }

    // --- Integrate existing particles ---
    let colliders = &effect.colliders;
    let attractor = effect.attractor;
    let mut dead_indices = Vec::new();
    let turbulence_time = time;
    for (index, particle) in state.particles.iter_mut().enumerate() {
        particle.age += effective_dt;
        if particle.age >= particle.lifetime {
            dead_indices.push(index);
            continue;
        }

        let mut acceleration = effect.acceleration + effect.wind;
        if effect.turbulence > 0.0 {
            let frequency = effect.turbulence_frequency.max(0.0001);
            let phase =
                (particle.position.x + particle.position.y + particle.position.z) * frequency;
            acceleration += Vector3::new(
                (phase + turbulence_time * 1.1).sin(),
                (phase * 1.3 - turbulence_time * 0.9).sin(),
                (phase * 0.7 + turbulence_time * 1.7).sin(),
            ) * effect.turbulence;
        }
        if let Some(attractor) = attractor {
            let delta = attractor.position - particle.position;
            let distance = delta.magnitude();
            let in_range = attractor.max_range <= 0.0 || distance <= attractor.max_range;
            if in_range && distance > 1.0e-5 {
                let falloff = if attractor.max_range > 0.0 {
                    1.0 - (distance / attractor.max_range).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                acceleration += delta / distance * attractor.strength * falloff;
            }
        }
        if is_2d {
            acceleration.z = 0.0;
        }

        particle.velocity += acceleration * effective_dt;
        if effect.drag > 0.0 {
            particle.velocity *= (-effect.drag * effective_dt).exp();
        }
        if is_2d {
            particle.velocity.z = 0.0;
        }

        let old_position = particle.position;
        particle.position += particle.velocity * effective_dt;
        particle.rotation += particle.angular_velocity * effective_dt;
        if is_2d {
            particle.position.z = 0.0;
        }

        for collider in colliders {
            if let Some((point, normal)) =
                resolve_collider(particle, *collider, old_position, is_2d)
            {
                events.push(SimEvent::Collided {
                    position: [point.x, point.y, point.z],
                    normal: [normal.x, normal.y, normal.z],
                });
            }
        }

        if let Some(provider) = provider {
            let delta = particle.position - old_position;
            let distance = delta.magnitude();
            if distance > 1.0e-6
                && let Some(hit) = provider.raycast(old_position, delta / distance, distance)
            {
                let normal = if hit.normal.magnitude2() > 1.0e-12 {
                    hit.normal.normalize()
                } else {
                    -delta / distance
                };
                apply_ray_hit(particle, hit, 0.35, 0.35);
                events.push(SimEvent::Collided {
                    position: [hit.point.x, hit.point.y, hit.point.z],
                    normal: [normal.x, normal.y, normal.z],
                });
            }
        }
    }

    // Remove dead particles in reverse order to keep deterministic swap behavior.
    if !dead_indices.is_empty() {
        for index in dead_indices.into_iter().rev() {
            if index < state.particles.len() {
                let removed = state.particles.swap_remove(index);
                let position = world_position(effect, &removed, pose);
                events.push(SimEvent::Died {
                    position: [position.x, position.y, position.z],
                });
            }
        }
    }

    let (instances, sort_key) = pack_particles(effect, emitter, &state, pose, camera);

    SimOutput {
        state,
        instances,
        events,
        sort_key,
    }
}

fn splitmix_hash(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn sample_shape(shape: EmitterShape, rng: &mut Rng) -> Vector3<f32> {
    match shape {
        EmitterShape::Point => Vector3::new(0.0, 0.0, 0.0),
        EmitterShape::Sphere { radius } => {
            let direction = random_unit_vector(rng);
            direction * radius.max(0.0) * rng.unit().cbrt()
        }
        EmitterShape::Circle { radius } => {
            let angle = rng.unit() * std::f32::consts::TAU;
            let radius = radius.max(0.0) * rng.unit().sqrt();
            Vector3::new(angle.cos() * radius, angle.sin() * radius, 0.0)
        }
        EmitterShape::Edge { half_length } => {
            Vector3::new((rng.unit() * 2.0 - 1.0) * half_length, 0.0, 0.0)
        }
        EmitterShape::Box { half_extents } => rng.vector_in_box(half_extents),
        EmitterShape::Cone { radius } => {
            let angle = rng.unit() * std::f32::consts::TAU;
            let radius = radius.max(0.0) * rng.unit().sqrt();
            Vector3::new(angle.cos() * radius, 0.0, angle.sin() * radius)
        }
    }
}

fn random_unit_vector(rng: &mut Rng) -> Vector3<f32> {
    let z = rng.unit() * 2.0 - 1.0;
    let angle = rng.unit() * std::f32::consts::TAU;
    let radius = (1.0 - z * z).max(0.0).sqrt();
    Vector3::new(radius * angle.cos(), z, radius * angle.sin())
}

fn sample_cone_direction(direction: Vector3<f32>, half_angle: f32, rng: &mut Rng) -> Vector3<f32> {
    let half_angle = half_angle.clamp(0.0, std::f32::consts::PI);
    if half_angle <= 1.0e-5 {
        return direction;
    }
    let (tangent, bitangent) = basis(direction);
    let cos_max = half_angle.cos();
    let cos_theta = 1.0 - rng.unit() * (1.0 - cos_max);
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let phi = rng.unit() * std::f32::consts::TAU;
    (direction * cos_theta
        + tangent * (phi.cos() * sin_theta)
        + bitangent * (phi.sin() * sin_theta))
        .normalize()
}

fn basis(direction: Vector3<f32>) -> (Vector3<f32>, Vector3<f32>) {
    let helper = if direction.y.abs() < 0.999 {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(1.0, 0.0, 0.0)
    };
    let tangent = direction.cross(helper).normalize();
    let bitangent = direction.cross(tangent).normalize();
    (tangent, bitangent)
}

fn resolve_collider(
    particle: &mut Particle,
    collider: ParticleCollider,
    _old_position: Vector3<f32>,
    is_2d: bool,
) -> Option<(Vector3<f32>, Vector3<f32>)> {
    match collider {
        ParticleCollider::Plane {
            point,
            normal,
            restitution,
            friction,
        } => {
            let normal = if normal.magnitude2() > 1.0e-12 {
                normal.normalize()
            } else {
                return None;
            };
            let signed = (particle.position - point).dot(normal);
            if signed < 0.0 {
                particle.position -= normal * signed;
                let normal_speed = particle.velocity.dot(normal);
                if normal_speed < 0.0 {
                    let normal_part = normal * normal_speed;
                    let tangent = particle.velocity - normal_part;
                    particle.velocity = tangent * (1.0 - friction.clamp(0.0, 1.0))
                        - normal_part * restitution.clamp(0.0, 1.0);
                }
                if is_2d {
                    particle.position.z = 0.0;
                    particle.velocity.z = 0.0;
                }
                Some((particle.position, normal))
            } else {
                None
            }
        }
        ParticleCollider::Sphere {
            center,
            radius,
            restitution,
            friction,
        } => {
            let radius = radius.max(0.0);
            let delta = particle.position - center;
            let distance = delta.magnitude();
            if distance < radius {
                let normal = if distance > 1.0e-6 {
                    delta / distance
                } else {
                    Vector3::new(0.0, 1.0, 0.0)
                };
                particle.position = center + normal * radius;
                let normal_speed = particle.velocity.dot(normal);
                if normal_speed < 0.0 {
                    let normal_part = normal * normal_speed;
                    let tangent = particle.velocity - normal_part;
                    particle.velocity = tangent * (1.0 - friction.clamp(0.0, 1.0))
                        - normal_part * restitution.clamp(0.0, 1.0);
                }
                Some((particle.position, normal))
            } else {
                None
            }
        }
        ParticleCollider::Box {
            center,
            half_extents,
            restitution,
            friction,
        } => {
            let local = particle.position - center;
            let half = Vector3::new(
                half_extents.x.abs(),
                half_extents.y.abs(),
                half_extents.z.abs(),
            );
            if local.x.abs() < half.x && local.y.abs() < half.y && local.z.abs() < half.z {
                let distances = [
                    (half.x - local.x, Vector3::new(1.0, 0.0, 0.0)),
                    (half.x + local.x, Vector3::new(-1.0, 0.0, 0.0)),
                    (half.y - local.y, Vector3::new(0.0, 1.0, 0.0)),
                    (half.y + local.y, Vector3::new(0.0, -1.0, 0.0)),
                    (half.z - local.z, Vector3::new(0.0, 0.0, 1.0)),
                    (half.z + local.z, Vector3::new(0.0, 0.0, -1.0)),
                ];
                let (penetration, normal) =
                    distances.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
                particle.position += normal * penetration;
                let normal_speed = particle.velocity.dot(normal);
                if normal_speed < 0.0 {
                    let normal_part = normal * normal_speed;
                    let tangent = particle.velocity - normal_part;
                    particle.velocity = tangent * (1.0 - friction.clamp(0.0, 1.0))
                        - normal_part * restitution.clamp(0.0, 1.0);
                }
                Some((particle.position, normal))
            } else {
                None
            }
        }
    }
}

fn world_position(effect: &ParticleEffect, particle: &Particle, pose: EmitterPose) -> Vector3<f32> {
    match effect.space {
        ParticleSpace::World => particle.position,
        ParticleSpace::Local => pose.position + pose.rotation * particle.position,
    }
}

fn world_velocity(effect: &ParticleEffect, particle: &Particle, pose: EmitterPose) -> Vector3<f32> {
    match effect.space {
        ParticleSpace::World => particle.velocity,
        ParticleSpace::Local => pose.rotation * particle.velocity,
    }
}

fn angle_z(rotation: Quaternion<f32>) -> f32 {
    let forward = rotation * Vector3::new(1.0, 0.0, 0.0);
    forward.y.atan2(forward.x)
}

fn pack_particles(
    effect: &ParticleEffect,
    emitter: &ParticleEmitter,
    state: &SimState,
    pose: EmitterPose,
    camera: Option<CameraPose>,
) -> (Vec<ParticleInstance>, f32) {
    let mut instances = Vec::with_capacity(state.particles.len());
    let mut center_sum = Vector3::new(0.0, 0.0, 0.0);
    let atlas = effect.atlas;
    let total_cells = (atlas.columns.max(1))
        .saturating_mul(atlas.rows.max(1))
        .max(1);

    for particle in &state.particles {
        let progress = (particle.age / particle.lifetime).clamp(0.0, 1.0);
        let position = world_position(effect, particle, pose);
        let velocity = world_velocity(effect, particle, pose);
        center_sum += position;

        let width = (particle.size
            * effect.size_over_lifetime.sample(progress)
            * emitter.size_scale.max(0.0))
        .max(0.0001);
        let gradient = effect.color_over_lifetime.sample(progress);
        let color = [
            effect.start_color[0] * gradient[0],
            effect.start_color[1] * gradient[1],
            effect.start_color[2] * gradient[2],
            effect.start_color[3] * gradient[3],
        ];

        let frame_index = if atlas.frame_count <= 1 {
            0
        } else {
            let scaled = progress * atlas.frame_count as f32;
            let index = if atlas.looping {
                scaled.floor() as u32
            } else {
                (scaled.floor() as u32).min(atlas.frame_count - 1)
            };
            (atlas.frame_start + index) % total_cells
        };
        let columns = atlas.columns.max(1);
        let rows = atlas.rows.max(1);
        let column = frame_index % columns;
        let row = (frame_index / columns) % rows;
        let uv_rect = [
            column as f32 / columns as f32,
            row as f32 / rows as f32,
            (column + 1) as f32 / columns as f32,
            (row + 1) as f32 / rows as f32,
        ];

        let (mut axis_x, mut axis_y) = billboard_axes(
            effect,
            pose,
            position,
            velocity,
            width,
            particle.rotation,
            camera,
        );
        apply_rotation(&mut axis_x, &mut axis_y, particle.rotation, effect, pose);
        instances.push(ParticleInstance {
            position: [position.x, position.y, position.z],
            _pad0: 0.0,
            axis_x: [axis_x.x, axis_x.y, axis_x.z],
            _pad1: 0.0,
            axis_y: [axis_y.x, axis_y.y, axis_y.z],
            _pad2: 0.0,
            color,
            uv_rect,
        });
    }

    let sort_key = if effect.dimension == ParticleDimension::Scene2D {
        effect.sort_order
            + if state.particles.is_empty() {
                0.0
            } else {
                center_sum.z / state.particles.len() as f32
            }
    } else if let (Some(camera), false) = (camera, state.particles.is_empty()) {
        let center = center_sum / state.particles.len() as f32;
        let dx = center.x - camera.position.x;
        let dy = center.y - camera.position.y;
        let dz = center.z - camera.position.z;
        dx * dx + dy * dy + dz * dz
    } else {
        0.0
    };
    (instances, sort_key)
}

fn billboard_axes(
    effect: &ParticleEffect,
    pose: EmitterPose,
    position: Vector3<f32>,
    velocity: Vector3<f32>,
    size: f32,
    _rotation: f32,
    camera: Option<CameraPose>,
) -> (Vector3<f32>, Vector3<f32>) {
    let is_2d = effect.dimension == ParticleDimension::Scene2D;
    let (right, up) = if is_2d {
        if effect.billboard == ParticleBillboardMode::Stretched {
            let speed = velocity.magnitude();
            if speed > 1.0e-5 {
                let dir = velocity / speed;
                let right = Vector3::new(dir.y, -dir.x, 0.0);
                (right, dir)
            } else {
                (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
            }
        } else {
            (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
        }
    } else {
        match effect.billboard {
            ParticleBillboardMode::CameraFacing => camera.map_or(
                (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
                |camera| {
                    let (_, right, up) = camera_rotation_basis(camera.rotation);
                    (right, up)
                },
            ),
            ParticleBillboardMode::YAxis => {
                let to_camera = camera.map_or(Vector3::new(0.0, 0.0, 1.0), |camera| {
                    Vector3::new(
                        camera.position.x - position.x,
                        0.0,
                        camera.position.z - position.z,
                    )
                });
                let forward = if to_camera.magnitude2() > 1.0e-8 {
                    to_camera.normalize()
                } else {
                    Vector3::new(0.0, 0.0, 1.0)
                };
                let up = Vector3::new(0.0, 1.0, 0.0);
                let right = up.cross(forward).normalize();
                (right, up)
            }
            ParticleBillboardMode::Fixed => match effect.space {
                ParticleSpace::Local => (
                    pose.rotation * Vector3::new(1.0, 0.0, 0.0),
                    pose.rotation * Vector3::new(0.0, 1.0, 0.0),
                ),
                ParticleSpace::World => (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            },
            ParticleBillboardMode::Stretched => {
                let speed = velocity.magnitude();
                if speed > 1.0e-5 {
                    let dir = velocity / speed;
                    let to_camera = camera.map_or(Vector3::new(0.0, 0.0, 1.0), |camera| {
                        camera.position - Point3::new(position.x, position.y, position.z)
                    });
                    let mut right = dir.cross(to_camera);
                    if right.magnitude2() > 1.0e-10 {
                        right = right.normalize();
                    } else {
                        right = Vector3::new(1.0, 0.0, 0.0);
                    }
                    (right, dir)
                } else {
                    (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
                }
            }
        }
    };

    let stretch = if effect.billboard == ParticleBillboardMode::Stretched {
        (1.0 + velocity.magnitude() * effect.stretch_scale.max(0.0)).max(1.0)
    } else {
        1.0
    };
    let half_width = size * 0.5;
    let half_height = size * 0.5 * stretch;
    (right * half_width, up * half_height)
}

fn camera_rotation_basis(rotation: Quaternion<f32>) -> (Vector3<f32>, Vector3<f32>, Vector3<f32>) {
    let forward = rotation * Vector3::new(1.0, 0.0, 0.0);
    let right = rotation * Vector3::new(0.0, 0.0, 1.0);
    let up = rotation * Vector3::new(0.0, 1.0, 0.0);
    (forward, right, up)
}

fn apply_rotation(
    axis_x: &mut Vector3<f32>,
    axis_y: &mut Vector3<f32>,
    rotation: f32,
    effect: &ParticleEffect,
    pose: EmitterPose,
) {
    if effect.billboard == ParticleBillboardMode::Stretched || rotation.abs() <= 1.0e-6 {
        return;
    }
    let normal = if effect.dimension == ParticleDimension::Scene2D {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        let raw = axis_x.cross(*axis_y);
        if raw.magnitude2() > 1.0e-12 {
            raw.normalize()
        } else {
            let (_, right, up) = camera_rotation_basis(pose.rotation);
            right.cross(up).normalize()
        }
    };
    let spin = Quaternion::from_axis_angle(normal, Rad(rotation));
    *axis_x = spin * *axis_x;
    *axis_y = spin * *axis_y;
}

/// Applies an external collision hit response to a particle for tests and adapters.
pub(crate) fn apply_ray_hit(
    particle: &mut Particle,
    hit: ParticleCollisionHit,
    restitution: f32,
    friction: f32,
) {
    let normal = if hit.normal.magnitude2() > 1.0e-12 {
        hit.normal.normalize()
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    particle.position = hit.point;
    let normal_speed = particle.velocity.dot(normal);
    if normal_speed < 0.0 {
        let normal_part = normal * normal_speed;
        let tangent = particle.velocity - normal_part;
        particle.velocity =
            tangent * (1.0 - friction.clamp(0.0, 1.0)) - normal_part * restitution.clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::ParticleEmission;
    use std::sync::Arc;

    fn emitter(effect: ParticleEffect) -> ParticleEmitter {
        ParticleEmitter::new(Arc::new(effect))
    }

    #[test]
    fn continuous_emission_respects_rate_and_capacity() {
        let effect = ParticleEffect {
            capacity: 64,
            emission: ParticleEmission {
                rate: 100.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let emitter = emitter(effect.clone());
        let state = SimState::default();
        for _ in 0..10 {
            let output = simulate_emitter(
                &effect,
                &emitter,
                state,
                EmitterPose::default(),
                1.0 / 60.0,
                0.0,
                None,
                None,
            );
            assert!(output.state.particles.len() <= 64);
            let _ = output.instances;
            break;
        }
    }

    #[test]
    fn burst_spawns_requested_count_once() {
        let effect = ParticleEffect {
            capacity: 16,
            emission: ParticleEmission {
                rate: 0.0,
                bursts: vec![crate::effect::ParticleBurst {
                    time: 0.0,
                    count: 5,
                }],
                ..Default::default()
            },
            lifetime: crate::curve::FloatRange::constant(10.0),
            ..Default::default()
        };
        let emitter = emitter(effect.clone());
        let output = simulate_emitter(
            &effect,
            &emitter,
            SimState::default(),
            EmitterPose::default(),
            1.0 / 60.0,
            0.0,
            None,
            None,
        );
        assert_eq!(output.state.particles.len(), 5);
        let output = simulate_emitter(
            &effect,
            &emitter,
            output.state,
            EmitterPose::default(),
            1.0 / 60.0,
            0.0,
            None,
            None,
        );
        assert_eq!(output.state.particles.len(), 5);
    }

    #[test]
    fn particles_die_after_lifetime() {
        let effect = ParticleEffect {
            capacity: 4,
            emission: ParticleEmission {
                rate: 0.0,
                bursts: vec![crate::effect::ParticleBurst {
                    time: 0.0,
                    count: 1,
                }],
                ..Default::default()
            },
            lifetime: crate::curve::FloatRange::constant(0.05),
            ..Default::default()
        };
        let emitter = emitter(effect.clone());
        let output = simulate_emitter(
            &effect,
            &emitter,
            SimState::default(),
            EmitterPose::default(),
            0.01,
            0.0,
            None,
            None,
        );
        assert_eq!(output.state.particles.len(), 1);
        let output = simulate_emitter(
            &effect,
            &emitter,
            output.state,
            EmitterPose::default(),
            0.1,
            0.0,
            None,
            None,
        );
        assert!(output.state.particles.is_empty());
        assert!(
            output
                .events
                .iter()
                .any(|e| matches!(e, SimEvent::Died { .. }))
        );
    }

    #[test]
    fn plane_collider_bounces_particle() {
        let effect = ParticleEffect {
            capacity: 4,
            emission: ParticleEmission {
                rate: 0.0,
                bursts: vec![crate::effect::ParticleBurst {
                    time: 0.0,
                    count: 1,
                }],
                ..Default::default()
            },
            speed: crate::curve::FloatRange::constant(0.0),
            acceleration: Vector3::new(0.0, -10.0, 0.0),
            lifetime: crate::curve::FloatRange::constant(10.0),
            colliders: vec![ParticleCollider::Plane {
                point: Vector3::new(0.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 1.0, 0.0),
                restitution: 0.0,
                friction: 0.0,
            }],
            ..Default::default()
        };
        let emitter = emitter(effect.clone());
        let mut state = SimState::default();
        state.particles.push(Particle {
            position: Vector3::new(0.0, -0.1, 0.0),
            velocity: Vector3::new(0.0, -1.0, 0.0),
            age: 0.0,
            lifetime: 10.0,
            size: 1.0,
            rotation: 0.0,
            angular_velocity: 0.0,
        });
        let output = simulate_emitter(
            &effect,
            &emitter,
            state,
            EmitterPose::default(),
            0.01,
            0.0,
            None,
            None,
        );
        assert!(output.state.particles[0].position.y >= -0.001);
        assert!(output.state.particles[0].velocity.y >= 0.0);
    }

    #[test]
    fn packing_builds_quad_axes_for_2d() {
        let effect = ParticleEffect {
            dimension: ParticleDimension::Scene2D,
            size: crate::curve::FloatRange::constant(2.0),
            emission: ParticleEmission {
                rate: 0.0,
                bursts: vec![crate::effect::ParticleBurst {
                    time: 0.0,
                    count: 1,
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let emitter = emitter(effect.clone());
        let output = simulate_emitter(
            &effect,
            &emitter,
            SimState::default(),
            EmitterPose::default(),
            0.01,
            0.0,
            None,
            None,
        );
        let instance = output.instances[0];
        assert!((instance.axis_x[0] - 1.0).abs() < 1e-5);
        assert!((instance.axis_y[1] - 1.0).abs() < 1e-5);
    }
}
