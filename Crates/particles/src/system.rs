//! ECS module, CPU simulation system, and 2D particle render layer.

use std::sync::Arc;

use cgmath::{Quaternion, Rotation3, Vector3};
use ignit_app::{LayerRenderer, Module, RenderLayer, RenderOverlayContext};
use ignit_ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit_ecs_bridge::{
    ActiveCamera, ActiveCamera2D, Camera2DComponent, DeltaTime, DeviceResource, Position,
    QueueResource, Rotation, SurfaceFormatResource, TotalTime, Transform2D,
};
use ignit_renderer::{
    Particle2DRenderer, ParticleBatch, ParticleInstance, ParticleRenderList, ParticleRenderTarget,
};
use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::component::{ParticleEmitter, ParticleEvent, ParticleRuntime};
use crate::effect::{
    ParticleCollisionProvider, ParticleCollisionWorld, ParticleDimension, ParticleEffect,
};
use crate::sim::{CameraPose, EmitterPose, SimEvent, simulate_emitter};

/// Adds ECS particle simulation and 3D/2D particle rendering to an app.
///
/// Register this module after gameplay and physics modules so emitters observe
/// the latest entity poses. For 2D scenes, register it after
/// [`Scene2DModule`](ignit_app::Scene2DModule) so particles draw over the 2D
/// world layer.
pub struct ParticleModule;

impl Module for ParticleModule {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_resource::<ParticleRenderList>().is_none() {
            ecs.insert_resource(ParticleRenderList::default());
        }
        if ecs.get_resource::<ParticleCollisionWorld>().is_none() {
            ecs.insert_resource(ParticleCollisionWorld { provider: None });
        }
        if ecs.get_resource::<Events<ParticleEvent>>().is_none() {
            ecs.insert_resource(Events::<ParticleEvent>::default());
        }
        vec![Box::new(ParticleSimulationSystem::new())]
    }

    fn register_overlays(
        &self,
        ecs: &mut World,
        layer_renderers: &mut Vec<Box<dyn LayerRenderer>>,
    ) {
        let format = ecs
            .get_resource::<SurfaceFormatResource>()
            .map(|format| format.0)
            .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb);
        let Some(device) = ecs.get_resource::<DeviceResource>() else {
            return;
        };
        layer_renderers.push(Box::new(Particle2DLayer {
            renderer: Particle2DRenderer::new(&device.0, format),
        }));
    }
}

struct SimulationJob {
    entity_index: usize,
    effect: Arc<ParticleEffect>,
    emitter: ParticleEmitter,
    state: crate::sim::SimState,
    pose: EmitterPose,
    camera: Option<CameraPose>,
    buffer: Option<Arc<Buffer>>,
    buffer_capacity: u32,
    had_runtime: bool,
}

/// Advances every [`ParticleEmitter`] and uploads canonical GPU batches.
pub struct ParticleSimulationSystem {
    access: ComponentAccess,
}

impl ParticleSimulationSystem {
    /// Creates the particle simulation system.
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<ParticleEmitter>()
                .writes::<ParticleRuntime>()
                .reads::<Position>()
                .reads::<Rotation>()
                .reads::<Transform2D>()
                .reads::<ActiveCamera>()
                .reads::<ActiveCamera2D>()
                .reads::<Camera2DComponent>(),
        }
    }
}

impl Default for ParticleSimulationSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl System for ParticleSimulationSystem {
    fn name(&self) -> &str {
        "sys_simulate_particles"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, commands: &mut Commands) {
        let (Some(device), Some(queue)) = (
            world.get_resource::<DeviceResource>(),
            world.get_resource::<QueueResource>(),
        ) else {
            return;
        };
        let device = device.0.clone();
        let queue = queue.0.clone();
        let delta = world
            .get_resource::<DeltaTime>()
            .map(|delta| delta.0 as f32)
            .unwrap_or(0.0);
        let time = world
            .get_resource::<TotalTime>()
            .map(|time| time.0 as f32)
            .unwrap_or(0.0);
        let camera = camera_pose(world);
        let provider: Option<Arc<dyn ParticleCollisionProvider>> = world
            .get_resource::<ParticleCollisionWorld>()
            .and_then(|world| world.provider.clone());

        let mut jobs = Vec::new();
        {
            let Some(emitters) = world.get_component_store::<ParticleEmitter>() else {
                if let Some(list) = world.get_resource::<ParticleRenderList>() {
                    list.clear();
                }
                return;
            };
            let mut runtimes = world.get_component_store_mut::<ParticleRuntime>();
            let positions = world.get_component_store::<Position>();
            let rotations = world.get_component_store::<Rotation>();
            let transforms_2d = world.get_component_store::<Transform2D>();

            for &entity_index in emitters.dense.as_slice() {
                let Some(emitter_index) = emitters.sparse.get(entity_index).copied().flatten()
                else {
                    continue;
                };
                let mut emitter = emitters.components[emitter_index].clone();
                let effect = Arc::clone(&emitter.effect);
                let (state, buffer, buffer_capacity, had_runtime) = match runtimes.as_mut() {
                    Some(store) => {
                        if let Some(index) = store.sparse.get(entity_index).copied().flatten() {
                            let runtime = &mut store.get_mut_store().components[index];
                            (
                                std::mem::take(&mut runtime.state),
                                runtime.buffer.clone(),
                                runtime.buffer_capacity,
                                true,
                            )
                        } else {
                            (crate::sim::SimState::default(), None, 0, false)
                        }
                    }
                    None => (crate::sim::SimState::default(), None, 0, false),
                };

                let mut state = state;
                if emitter.restart_requested {
                    state.reset();
                    emitter.restart_requested = false;
                }

                let pose = match effect.dimension {
                    ParticleDimension::Scene3D => EmitterPose {
                        position: positions
                            .as_ref()
                            .and_then(|store| store.sparse.get(entity_index).copied().flatten())
                            .map(|index| positions.as_ref().unwrap().components[index].0)
                            .map(|point| Vector3::new(point.x, point.y, point.z))
                            .unwrap_or_else(|| Vector3::new(0.0, 0.0, 0.0)),
                        rotation: rotations
                            .as_ref()
                            .and_then(|store| store.sparse.get(entity_index).copied().flatten())
                            .map(|index| rotations.as_ref().unwrap().components[index].0)
                            .unwrap_or_else(identity_quaternion),
                    },
                    ParticleDimension::Scene2D => {
                        let transform = transforms_2d
                            .as_ref()
                            .and_then(|store| store.sparse.get(entity_index).copied().flatten())
                            .map(|index| transforms_2d.as_ref().unwrap().components[index])
                            .unwrap_or_else(Transform2D::identity);
                        EmitterPose {
                            position: Vector3::new(transform.position.x, transform.position.y, 0.0),
                            rotation: Quaternion::from_angle_z(cgmath::Rad(transform.rotation)),
                        }
                    }
                };
                jobs.push(SimulationJob {
                    entity_index,
                    effect,
                    emitter,
                    state,
                    pose,
                    camera,
                    buffer,
                    buffer_capacity,
                    had_runtime,
                });
            }
        }

        if jobs.is_empty() {
            if let Some(list) = world.get_resource::<ParticleRenderList>() {
                list.clear();
            }
            return;
        }

        use rayon::prelude::*;
        let provider_ref = provider.as_deref();
        let outputs: Vec<_> = jobs
            .into_par_iter()
            .map(|job| {
                let SimulationJob {
                    entity_index,
                    effect,
                    emitter,
                    state,
                    pose,
                    camera,
                    buffer,
                    buffer_capacity,
                    had_runtime,
                } = job;
                let output = simulate_emitter(
                    &effect,
                    &emitter,
                    state,
                    pose,
                    delta,
                    time,
                    camera,
                    provider_ref,
                );
                (
                    entity_index,
                    effect,
                    emitter,
                    buffer,
                    buffer_capacity,
                    had_runtime,
                    output,
                )
            })
            .collect();

        let mut batches = Vec::with_capacity(outputs.len());
        let mut events = Vec::new();
        let mut updated_emitters: Vec<(usize, ParticleEmitter)> = Vec::new();

        for (entity_index, effect, emitter, buffer, buffer_capacity, had_runtime, output) in outputs
        {
            let count = output.instances.len() as u32;
            let needed = output.instances.len() as u64 * ParticleInstance::BYTE_SIZE;
            let mut buffer = buffer;
            let mut capacity = buffer_capacity;
            if count > 0 && needed > capacity as u64 * ParticleInstance::BYTE_SIZE {
                let new_capacity = (count.next_power_of_two()).max(64);
                buffer = Some(Arc::new(device.create_buffer(&BufferDescriptor {
                    label: Some("Ignit::ParticleInstanceBuffer"),
                    size: new_capacity as u64 * ParticleInstance::BYTE_SIZE,
                    usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::STORAGE,
                    mapped_at_creation: false,
                })));
                capacity = new_capacity;
            }
            if let Some(buffer) = buffer.as_ref()
                && !output.instances.is_empty()
            {
                queue.write_buffer(buffer, 0, bytemuck::cast_slice(&output.instances));
            }

            if let Some(buffer) = buffer.clone() {
                batches.push(Arc::new(ParticleBatch {
                    instances: buffer,
                    count,
                    material: effect.material.clone(),
                    target: match effect.dimension {
                        ParticleDimension::Scene3D => ParticleRenderTarget::Scene3D,
                        ParticleDimension::Scene2D => ParticleRenderTarget::Scene2D,
                    },
                    sort_key: output.sort_key,
                    owner: entity_index as u64,
                }));
            }

            let runtime = ParticleRuntime {
                state: output.state,
                buffer,
                buffer_capacity: capacity,
            };
            if had_runtime {
                if let Some(store) = world.get_component_store_mut::<ParticleRuntime>()
                    && let Some(index) = store.sparse.get(entity_index).copied().flatten()
                {
                    store.get_mut_store().components[index] = runtime;
                }
            } else {
                let entity = Entity::new(entity_index, world.generation(entity_index));
                commands.attach_component(&entity, runtime);
            }

            updated_emitters.push((entity_index, emitter));

            let entity = Entity::new(entity_index, world.generation(entity_index));
            for event in output.events {
                events.push(match event {
                    SimEvent::Died { position } => ParticleEvent::Died {
                        emitter: entity,
                        position,
                    },
                    SimEvent::Collided { position, normal } => ParticleEvent::Collided {
                        emitter: entity,
                        position,
                        normal,
                    },
                });
            }
        }

        // Restore the cleared restart flag for emitters that requested a restart.
        if let Some(store) = world.get_component_store_mut::<ParticleEmitter>() {
            for (entity_index, emitter) in updated_emitters {
                if let Some(index) = store.sparse.get(entity_index).copied().flatten() {
                    store.get_mut_store().components[index].restart_requested =
                        emitter.restart_requested;
                }
            }
        }

        if let Some(mut event_queue) = world.get_resource_mut::<Events<ParticleEvent>>() {
            for event in events {
                event_queue.send(event);
            }
        }
        if let Some(list) = world.get_resource::<ParticleRenderList>() {
            list.replace(batches);
        }
    }
}

fn identity_quaternion() -> Quaternion<f32> {
    Quaternion::new(1.0, 0.0, 0.0, 0.0)
}

fn camera_pose(world: &World) -> Option<CameraPose> {
    let active = world.get_resource::<ActiveCamera>()?.0;
    let position = world.get_component_store::<Position>()?;
    let rotation = world.get_component_store::<Rotation>()?;
    let position_index = position.sparse.get(active.index).copied().flatten()?;
    let rotation_index = rotation.sparse.get(active.index).copied().flatten()?;
    Some(CameraPose {
        position: position.components[position_index].0,
        rotation: rotation.components[rotation_index].0,
    })
}

fn active_camera_2d(world: &World) -> ignit_2d::Camera2D {
    let Some(active) = world.get_resource::<ActiveCamera2D>() else {
        return ignit_2d::Camera2D::default();
    };
    world
        .get_component_store::<Camera2DComponent>()
        .and_then(|store| store.get_component(active.0.index).cloned())
        .map(|camera| camera.0)
        .unwrap_or_default()
}

/// Main-encoder layer drawing 2D particle batches over the world-2D scene.
struct Particle2DLayer {
    renderer: Particle2DRenderer,
}

impl LayerRenderer for Particle2DLayer {
    fn layer(&self) -> RenderLayer {
        RenderLayer::World2D
    }

    fn debug_name(&self) -> &str {
        "ignit-particles-2d"
    }

    fn is_visible(&self, ecs: &World) -> bool {
        ecs.get_resource::<ParticleRenderList>()
            .is_some_and(|list| {
                list.snapshot()
                    .iter()
                    .any(|batch| batch.target == ParticleRenderTarget::Scene2D && batch.count > 0)
            })
    }

    fn render(&mut self, ctx: RenderOverlayContext) {
        let Some(list) = ctx.ecs.get_resource::<ParticleRenderList>() else {
            return;
        };
        let batches = list.snapshot();
        if !batches
            .iter()
            .any(|batch| batch.target == ParticleRenderTarget::Scene2D && batch.count > 0)
        {
            return;
        }
        let Some(encoder) = ctx.encoder else {
            return;
        };
        let camera = active_camera_2d(ctx.ecs);
        let view_projection =
            camera.build_view_projection_matrix(ctx.screen_size.0, ctx.screen_size.1);
        let view_projection: [[f32; 4]; 4] = view_projection.into();
        self.renderer.render(
            ctx.device,
            ctx.queue,
            encoder,
            ctx.target_view,
            view_projection,
            &batches,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::ParticleEmission;
    use ignit_renderer::ParticleMaterial;

    #[test]
    fn module_registers_particle_resources() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut world = World::new();
        let systems = ParticleModule.setup(&mut world, &device, &queue);
        assert_eq!(systems.len(), 1);
        assert!(world.get_resource::<ParticleRenderList>().is_some());
        assert!(world.get_resource::<ParticleCollisionWorld>().is_some());
        assert!(world.get_resource::<Events<ParticleEvent>>().is_some());
    }

    #[test]
    fn simulation_system_creates_runtime_and_batch() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = Arc::new(device);
        let queue = Arc::new(queue);
        let mut world = World::new();
        world.insert_resource(DeviceResource(Arc::clone(&device)));
        world.insert_resource(QueueResource(Arc::clone(&queue)));
        world.insert_resource(DeltaTime(1.0 / 60.0));
        world.insert_resource(TotalTime(0.1));
        let systems = ParticleModule.setup(&mut world, &device, &queue);
        let _ = systems;
        let effect = ParticleEffect {
            emission: ParticleEmission {
                rate: 0.0,
                bursts: vec![crate::effect::ParticleBurst {
                    time: 0.0,
                    count: 2,
                }],
                ..Default::default()
            },
            material: ParticleMaterial::default(),
            ..Default::default()
        };
        let emitter_entity = world.spawn_bundle((
            Position::default(),
            Rotation::identity(),
            ParticleEmitter::new(Arc::new(effect)),
        ));
        let mut system = ParticleSimulationSystem::new();
        let mut commands = Commands::new();
        system.run(&world, &mut commands);
        commands.flush(&mut world).unwrap();
        assert!(
            world
                .get_component_store::<ParticleRuntime>()
                .is_some_and(|store| store
                    .sparse
                    .get(emitter_entity.index)
                    .copied()
                    .flatten()
                    .is_some())
        );

        // The second frame simulates the already-realized runtime and publishes
        // a drawable batch.
        let mut commands = Commands::new();
        system.run(&world, &mut commands);
        commands.flush(&mut world).unwrap();
        let batches = world
            .get_resource::<ParticleRenderList>()
            .expect("render list resource")
            .snapshot();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].count, 2);
    }
}
