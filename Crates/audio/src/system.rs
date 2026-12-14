use cgmath::{Point3, Quaternion};
use glam::{Quat, Vec3};
use hashbrown::HashSet;
use ignit_ecs::{Commands, ComponentAccess, Events, System, World};
use ignit_ecs_bridge::{ActiveCamera, DeltaTime, Position, Rotation};

use crate::{
    AudioAssets, AudioClipState, AudioDiagnostics, AudioEngine, AudioEvent, AudioListener,
    AudioOcclusionFactor, AudioPlayback, AudioSettings, AudioSource,
};

/// Applies [`AudioSettings`] to the mixer, polls clip loading, processes
/// [`AudioEvent`]s, and refreshes [`AudioDiagnostics`].
///
/// The system runs in the game schedule. Register [`AudioModule`] after the
/// modules that move the listener and emitters so the mixer sees the final
/// frame transforms.
///
/// [`AudioModule`]: crate::AudioModule
pub struct AudioSystem {
    access: ComponentAccess,
}

impl Default for AudioSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSystem {
    /// Creates the system with its ECS access declaration.
    pub fn new() -> Self {
        Self {
            access: ComponentAccess::new()
                .writes::<AudioEngine>()
                .reads::<AudioSettings>()
                .writes::<AudioAssets>()
                .writes::<Events<AudioEvent>>()
                .reads::<ActiveCamera>()
                .reads::<DeltaTime>()
                .reads::<AudioListener>()
                .reads::<AudioOcclusionFactor>()
                .reads::<AudioSource>()
                .reads::<Position>()
                .reads::<Rotation>()
                .writes::<AudioPlayback>()
                .writes::<AudioDiagnostics>(),
        }
    }
}

impl System for AudioSystem {
    fn name(&self) -> &str {
        "sys_audio"
    }

    fn access(&self) -> &ComponentAccess {
        &self.access
    }

    fn run(&mut self, world: &World, _commands: &mut Commands) {
        let Some(mut engine) = world.get_resource_mut::<AudioEngine>() else {
            return;
        };

        if let Some(settings) = world.get_resource::<AudioSettings>() {
            engine.apply_settings(&settings);
        }

        let delta_seconds = world
            .get_resource::<DeltaTime>()
            .map_or(0.0, |delta| delta.0 as f32);
        let (position, orientation) = resolve_listener(world);
        engine.set_listener_pose(position, orientation, delta_seconds);

        let Some(mut assets) = world.get_resource_mut::<AudioAssets>() else {
            return;
        };
        assets.poll();

        if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
            for event in events.drain() {
                engine.handle_event(event, &mut assets);
            }
        }

        engine.flush_pending(&assets);
        update_emitters(&mut engine, world, &mut assets, delta_seconds);
        engine.tick();

        if let Some(mut diagnostics) = world.get_resource_mut::<AudioDiagnostics>() {
            engine.write_diagnostics(&mut diagnostics);
            diagnostics.loaded_clips = assets.loaded_count();
            diagnostics.failed_clips = assets.failed_count();
        }
    }
}

fn resolve_listener(world: &World) -> (Vec3, Quat) {
    let positions = world.get_component_store::<Position>();
    let rotations = world.get_component_store::<Rotation>();

    let explicit = world
        .get_component_store::<AudioListener>()
        .and_then(|store| {
            world.entities().find(|entity| {
                store
                    .get_component(entity.index)
                    .is_some_and(|listener| listener.enabled)
            })
        });

    let entity = explicit.or_else(|| world.get_resource::<ActiveCamera>().map(|camera| camera.0));
    let Some(entity) = entity else {
        return (Vec3::ZERO, Quat::IDENTITY);
    };

    let position = positions
        .as_ref()
        .and_then(|store| store.get_component(entity.index))
        .map_or(Vec3::ZERO, |position| to_glam_point(position.0));
    let orientation = rotations
        .as_ref()
        .and_then(|store| store.get_component(entity.index))
        .map_or(Quat::IDENTITY, |rotation| to_glam_quat(rotation.0));

    (position, orientation)
}

fn update_emitters(
    engine: &mut AudioEngine,
    world: &World,
    assets: &mut AudioAssets,
    delta_seconds: f32,
) {
    let positions = world.get_component_store::<Position>();
    let sources = world.get_component_store::<AudioSource>();
    let occlusion = world.get_component_store::<AudioOcclusionFactor>();
    let mut playback = world.get_component_store_mut::<AudioPlayback>();

    let mut active = HashSet::new();
    let mut snapshots = Vec::new();

    if let Some(sources) = sources.as_ref() {
        for entity in world.entities() {
            let Some(source) = sources.get_component(entity.index) else {
                continue;
            };
            active.insert(entity);

            if matches!(assets.state(&source.clip), AudioClipState::Unloaded) {
                assets.load(source.clip.clone());
            }

            let position = positions
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .map(|position| position.0);
            let factor = occlusion
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .map_or(1.0, |factor| factor.0);
            snapshots.push((
                entity,
                engine.update_emitter(entity, source, position, assets, factor, delta_seconds),
            ));
        }
    }

    engine.retain_emitters(&active);

    if let Some(store) = playback.as_mut() {
        for (entity, snapshot) in snapshots {
            if let Some(existing) = store.get_component_mut(entity.index) {
                *existing = snapshot;
            } else {
                store.get_mut_store().attach(entity.index, snapshot);
            }
        }
    }
}

fn to_glam_point(point: Point3<f32>) -> Vec3 {
    Vec3::new(point.x, point.y, point.z)
}

fn to_glam_quat(rotation: Quaternion<f32>) -> Quat {
    Quat::from_xyzw(rotation.v.x, rotation.v.y, rotation.v.z, rotation.s)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use cgmath::{Rad, Rotation3};

    use crate::{AudioClipHandle, AudioPlaybackState, PlaybackSettings};

    #[test]
    fn system_publishes_diagnostics_without_a_device() {
        let mut world = World::new();
        world.insert_resource(AudioEngine::disabled());
        let mut settings = AudioSettings::new();
        settings.set_master_volume(0.5);
        world.insert_resource(settings);
        world.insert_resource(AudioAssets::new());
        world.insert_resource(Events::<AudioEvent>::new());
        world.insert_resource(AudioDiagnostics::default());

        let mut system = AudioSystem::new();
        system.run(&world, &mut Commands::new());

        let diagnostics = world
            .get_resource::<AudioDiagnostics>()
            .expect("diagnostics resource");
        assert_eq!(diagnostics.master_volume, 0.5);
        assert!(!diagnostics.status.is_active());
        assert_eq!(diagnostics.bus_count, 0);
        assert!(diagnostics.bus_volumes.is_empty());
        assert_eq!(diagnostics.loaded_clips, 0);
        assert_eq!(diagnostics.failed_clips, 0);
    }

    #[test]
    fn cgmath_identity_matches_glam_identity() {
        assert_eq!(
            to_glam_quat(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
            Quat::IDENTITY
        );
    }

    #[test]
    fn cgmath_yaw_maps_to_the_same_forward_vector() {
        let rotation = Quaternion::from_axis_angle(
            cgmath::Vector3::unit_y(),
            Rad(std::f32::consts::FRAC_PI_2),
        );
        let glam = to_glam_quat(rotation);
        let forward = glam * Vec3::NEG_Z;
        assert!((forward - Vec3::NEG_X).length() < 1e-5);
    }

    #[test]
    fn points_convert_without_axis_swaps() {
        let point = Point3::new(1.0, 2.0, 3.0);
        assert_eq!(to_glam_point(point), Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn spatial_source_plays_through_the_system() {
        let mut world = World::new();
        let camera = world.spawn_bundle((
            Position(Point3::new(0.0, 0.0, 0.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        world.insert_resource(ActiveCamera(camera));

        let frames: Arc<[kira::Frame]> = (0..2_205)
            .map(|index| {
                let time = index as f32 / 44_100.0;
                let sample = (time * 440.0 * std::f32::consts::TAU).sin() * 0.1;
                kira::Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect::<Vec<_>>()
            .into();
        let data = kira::sound::static_sound::StaticSoundData {
            sample_rate: 44_100,
            frames,
            settings: kira::sound::static_sound::StaticSoundSettings::default(),
            slice: None,
        };

        let handle = AudioClipHandle::new("Audio/system-test.wav");
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(handle.clone(), data);
        world.insert_resource(assets);

        let engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");
        world.insert_resource(engine);
        world.insert_resource(Events::<AudioEvent>::new());
        world.insert_resource(AudioDiagnostics::default());
        let probe = world.spawn_bundle((AudioPlayback::default(),));
        world.despawn_entity(&probe);

        let source = world.spawn_bundle((
            AudioSource::new(handle)
                .with_settings(PlaybackSettings::new().with_looping(true).with_volume(0.05)),
            Position(Point3::new(2.0, 0.0, 0.0)),
        ));

        let mut system = AudioSystem::new();
        system.run(&world, &mut Commands::new());

        let playback = world
            .get_component_store::<AudioPlayback>()
            .and_then(|store| store.get_component(source.index).copied())
            .expect("playback component");
        assert_eq!(playback.state, AudioPlaybackState::Playing);
    }

    #[test]
    fn listener_falls_back_to_the_active_camera() {
        let mut world = World::new();
        let camera = world.spawn_bundle((
            Position(Point3::new(4.0, 5.0, 6.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        world.insert_resource(ActiveCamera(camera));

        let (position, orientation) = resolve_listener(&world);
        assert_eq!(position, Vec3::new(4.0, 5.0, 6.0));
        assert_eq!(orientation, Quat::IDENTITY);
    }

    #[test]
    fn explicit_listener_wins_over_the_camera() {
        let mut world = World::new();
        let camera = world.spawn_bundle((
            Position(Point3::new(4.0, 5.0, 6.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        let listener = world.spawn_bundle((
            Position(Point3::new(-1.0, -2.0, -3.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
            AudioListener::new(),
        ));
        world.insert_resource(ActiveCamera(camera));
        assert!(listener.index != camera.index);

        let (position, _) = resolve_listener(&world);
        assert_eq!(position, Vec3::new(-1.0, -2.0, -3.0));
    }
}
