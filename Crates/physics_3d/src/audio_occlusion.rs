//! Physics-driven audio occlusion.
//!
//! Add [`PhysicsAudioOcclusion`] after `PhysicsModule3D` to write an
//! [`AudioOcclusionFactor`] for every spatial `AudioSource`. The audio system
//! turns that factor into volume and lowpass changes. The audio crate never
//! depends on Rapier.

use cgmath::{InnerSpace, Point3};
use ignit_app::Module;
use ignit_audio::{AudioListener, AudioOcclusionFactor, AudioSource};
use ignit_ecs::{ComponentAccess, System, World};
use ignit_ecs_bridge::{ActiveCamera, Position};
use ignit_physics::QueryFilter;
use wgpu::{Device, Queue};

use crate::world::PhysicsWorld3D;

/// Writes line-of-sight factors for spatial audio sources.
#[derive(Debug, Clone, Copy, Default)]
pub struct PhysicsAudioOcclusion;

impl PhysicsAudioOcclusion {
    /// Creates the module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for PhysicsAudioOcclusion {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        if ecs.get_component_store::<AudioOcclusionFactor>().is_none() {
            let probe = ecs.spawn_bundle((AudioOcclusionFactor::default(),));
            ecs.despawn_entity(&probe);
        }
        vec![Box::new(PhysicsAudioOcclusionSystem::new())]
    }
}

struct PhysicsAudioOcclusionSystem {
    access: ComponentAccess,
}

impl PhysicsAudioOcclusionSystem {
    fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .reads::<PhysicsWorld3D>()
                .reads::<Position>()
                .reads::<AudioSource>()
                .reads::<AudioListener>()
                .reads::<ActiveCamera>()
                .writes::<AudioOcclusionFactor>(),
        }
    }
}

impl System for PhysicsAudioOcclusionSystem {
    fn name(&self) -> &str {
        "sys_physics_audio_occlusion"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut ignit_ecs::Commands) {
        let Some(sources) = world.get_component_store::<AudioSource>() else {
            return;
        };
        let Some(positions) = world.get_component_store::<Position>() else {
            return;
        };
        let Some(factors) = world.get_component_store_mut::<AudioOcclusionFactor>() else {
            return;
        };
        let physics = world.get_resource::<PhysicsWorld3D>();
        let listener = listener_pose(world);

        for entity in world.entities() {
            let Some(source) = sources.get_component(entity.index) else {
                continue;
            };
            let Some(source_position) = positions.get_component(entity.index) else {
                continue;
            };

            let factor = if !source.settings.spatial || !source.settings.occlusion {
                1.0
            } else if let (Some(physics), Some((listener_entity, listener_position))) =
                (physics.as_deref(), listener)
            {
                visibility(
                    physics,
                    entity,
                    source_position.0,
                    listener_entity,
                    listener_position,
                )
            } else {
                1.0
            };

            if let Some(existing) = factors.get_mut_store().get_component_mut(entity.index) {
                existing.0 = factor;
            } else {
                factors
                    .get_mut_store()
                    .attach(entity.index, AudioOcclusionFactor(factor));
            }
        }
    }
}

fn visibility(
    physics: &PhysicsWorld3D,
    source_entity: ignit_ecs::Entity,
    source: Point3<f32>,
    listener_entity: ignit_ecs::Entity,
    listener: Point3<f32>,
) -> f32 {
    let delta = source - listener;
    let distance = delta.magnitude();
    if distance <= 1e-5 {
        return 1.0;
    }
    let direction = delta / distance;
    let mut filter = QueryFilter::new();
    if let Some(handle) = physics.handle_for(source_entity) {
        filter = filter.excluding(handle);
    }
    if let Some(hit) = physics.cast_ray(listener, direction, distance - 0.05, &filter)
        && hit.entity != listener_entity
        && hit.entity != source_entity
    {
        return 0.0;
    }
    1.0
}

fn listener_pose(world: &World) -> Option<(ignit_ecs::Entity, Point3<f32>)> {
    let explicit = world
        .get_component_store::<AudioListener>()
        .and_then(|store| {
            world.entities().find(|entity| {
                store
                    .get_component(entity.index)
                    .is_some_and(|listener| listener.enabled)
            })
        });
    let entity =
        explicit.or_else(|| world.get_resource::<ActiveCamera>().map(|camera| camera.0))?;
    let position = world
        .get_component_store::<Position>()
        .and_then(|store| store.get_component(entity.index).copied())?;
    Some((entity, position.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_ecs::World;
    use ignit_ecs_bridge::{ActiveCamera, Position};
    use ignit_physics::QueryFilter;

    #[test]
    fn missing_physics_leaves_the_source_clear() {
        let mut world = World::new();
        let camera = world.spawn_bundle((Position(Point3::new(0.0, 0.0, 0.0)),));
        world.insert_resource(ActiveCamera(camera));
        let source = world.spawn_bundle((
            AudioSource::new("Audio/test.wav"),
            Position(Point3::new(5.0, 0.0, 0.0)),
            AudioOcclusionFactor::default(),
        ));

        let mut system = PhysicsAudioOcclusionSystem::new();
        system.run(&world, &mut ignit_ecs::Commands::new());

        let factor = world
            .get_component_store::<AudioOcclusionFactor>()
            .and_then(|store| store.get_component(source.index).copied())
            .expect("occlusion factor");
        assert_eq!(factor.0, 1.0);
    }

    #[test]
    fn query_filter_default_is_valid() {
        let _ = QueryFilter::new();
    }
}
