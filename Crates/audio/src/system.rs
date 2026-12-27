use cgmath::{Point3, Quaternion};
use glam::{Quat, Vec3};
use hashbrown::HashSet;
use ignit_ecs::{Commands, ComponentAccess, Entity, Events, System, World};
use ignit_ecs_bridge::{ActiveCamera, DeltaTime, Position, Rotation, TotalTime};

use crate::{
    AudioAssets, AudioClipState, AudioDiagnostics, AudioEngine, AudioEvent, AudioInspection,
    AudioListener, AudioOcclusionFactor, AudioPlayback, AudioSettings, AudioSource, AudioZone,
    AudioZoneEvent, AudioZoneEventKind, AudioZoneState, AudioZoneTrigger, AudioZoneTriggerMode,
    PlaybackSettings,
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
                .writes::<AudioInspection>()
                .writes::<Events<AudioEvent>>()
                .reads::<ActiveCamera>()
                .reads::<DeltaTime>()
                .reads::<AudioListener>()
                .reads::<AudioOcclusionFactor>()
                .reads::<AudioSource>()
                .reads::<AudioZone>()
                .reads::<AudioZoneTrigger>()
                .reads::<TotalTime>()
                .reads::<Position>()
                .reads::<Rotation>()
                .writes::<AudioPlayback>()
                .writes::<AudioZoneState>()
                .writes::<Events<AudioZoneEvent>>()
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

        let total_time = world.get_resource::<TotalTime>().map_or(0.0, |time| time.0);
        update_zones(
            world,
            Point3::new(position.x, position.y, position.z),
            total_time,
        );

        let preview_clip = world
            .get_resource::<AudioInspection>()
            .and_then(|inspection| inspection.preview().cloned());
        let Some(mut assets) = world.get_resource_mut::<AudioAssets>() else {
            return;
        };
        assets.poll();
        // Decode and analyze the previewed clip even when no output device is
        // active, so editor visualizations can render without playback.
        if let Some(clip) = preview_clip
            && matches!(assets.state(&clip), AudioClipState::Unloaded)
        {
            assets.load(clip);
        }

        if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
            for event in events.drain() {
                engine.handle_event(event, &mut assets);
            }
        }

        engine.flush_pending(&assets);
        update_emitters(&mut engine, world, &mut assets, delta_seconds);
        engine.tick();

        if let Some(mut inspection) = world.get_resource_mut::<AudioInspection>() {
            assets.sync_inspection(&mut inspection);
        }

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
    let zones = zone_entries(world);
    let zone_state = world
        .get_resource::<AudioZoneState>()
        .map(|state| state.clone());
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
            let emitter_zone = position
                .and_then(|position| pick_zone(&zones, position))
                .map(|zone| zone.entity);
            let acoustics = emitter_zone
                .and_then(|zone| zones.iter().find(|entry| entry.entity == zone))
                .map(|entry| entry.zone.acoustics);
            let muffle = muffle_for(
                zone_state.as_ref().and_then(|state| state.listener_zone),
                emitter_zone,
                &zones,
            );
            snapshots.push((
                entity,
                engine.update_emitter(
                    entity,
                    source,
                    position,
                    assets,
                    factor,
                    muffle,
                    acoustics,
                    delta_seconds,
                ),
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

#[derive(Clone, Debug)]
struct ZoneEntry {
    entity: Entity,
    zone: AudioZone,
    center: Point3<f32>,
    rotation: Quaternion<f32>,
}

fn zone_entries(world: &World) -> Vec<ZoneEntry> {
    let Some(zones) = world.get_component_store::<AudioZone>() else {
        return Vec::new();
    };
    let Some(positions) = world.get_component_store::<Position>() else {
        return Vec::new();
    };
    let rotations = world.get_component_store::<Rotation>();
    let mut entries: Vec<ZoneEntry> = world
        .entities()
        .filter_map(|entity| {
            let zone = zones.get_component(entity.index)?;
            if !zone.enabled {
                return None;
            }
            let center = positions.get_component(entity.index)?.0;
            let rotation = rotations
                .as_ref()
                .and_then(|store| store.get_component(entity.index))
                .map_or(Quaternion::new(1.0, 0.0, 0.0, 0.0), |rotation| rotation.0);
            Some(ZoneEntry {
                entity,
                zone: zone.clone(),
                center,
                rotation,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.zone
            .priority
            .cmp(&a.zone.priority)
            .then_with(|| zone_volume(&a.zone).total_cmp(&zone_volume(&b.zone)))
    });
    entries
}

fn zone_volume(zone: &AudioZone) -> f32 {
    match zone.shape {
        crate::AudioZoneShape::Sphere { radius } => {
            4.0 / 3.0 * std::f32::consts::PI * radius.max(0.0).powi(3)
        }
        crate::AudioZoneShape::Box { half_extents } => {
            8.0 * half_extents.x.max(0.0) * half_extents.y.max(0.0) * half_extents.z.max(0.0)
        }
    }
}

fn pick_zone(zones: &[ZoneEntry], position: Point3<f32>) -> Option<&ZoneEntry> {
    zones.iter().find(|entry| {
        entry
            .zone
            .contains_oriented(entry.center, entry.rotation, position)
    })
}

fn muffle_for(
    listener_zone: Option<Entity>,
    emitter_zone: Option<Entity>,
    zones: &[ZoneEntry],
) -> f32 {
    let Some(listener_entity) = listener_zone else {
        return emitter_zone
            .and_then(|zone| zones.iter().find(|entry| entry.entity == zone))
            .map_or(
                0.0,
                |entry| {
                    if entry.zone.audible_outside { 0.0 } else { 1.0 }
                },
            );
    };
    if emitter_zone == Some(listener_entity) {
        return 0.0;
    }
    let Some(listener) = zones.iter().find(|entry| entry.entity == listener_entity) else {
        return 0.0;
    };
    if !listener.zone.audible_outside && emitter_zone != Some(listener_entity) {
        1.0
    } else {
        listener.zone.isolation.clamp(0.0, 1.0)
    }
}

fn update_zones(world: &World, listener: Point3<f32>, now: f64) {
    let zones = zone_entries(world);
    let matching: Vec<Entity> = zones
        .iter()
        .filter(|entry| {
            entry
                .zone
                .contains_oriented(entry.center, entry.rotation, listener)
        })
        .map(|entry| entry.entity)
        .collect();

    let previous = world
        .get_resource::<AudioZoneState>()
        .map(|state| state.listener_zones.clone())
        .unwrap_or_default();

    let entered: Vec<Entity> = matching
        .iter()
        .copied()
        .filter(|entity| !previous.contains(entity))
        .collect();
    let exited: Vec<Entity> = previous
        .iter()
        .copied()
        .filter(|entity| !matching.contains(entity))
        .collect();

    if (!entered.is_empty() || !exited.is_empty())
        && let Some(mut events) = world.get_resource_mut::<Events<AudioZoneEvent>>()
    {
        for zone in &entered {
            events.send(AudioZoneEvent {
                zone: *zone,
                kind: AudioZoneEventKind::Entered,
            });
        }
        for zone in &exited {
            events.send(AudioZoneEvent {
                zone: *zone,
                kind: AudioZoneEventKind::Exited,
            });
        }
    }

    let triggers: Vec<(Entity, AudioZoneTrigger, Point3<f32>)> = zones
        .iter()
        .filter_map(|entry| {
            let trigger = world
                .get_component_store::<AudioZoneTrigger>()
                .and_then(|store| store.get_component(entry.entity.index).cloned())?;
            Some((entry.entity, trigger, entry.center))
        })
        .collect();

    let Some(mut state) = world.get_resource_mut::<AudioZoneState>() else {
        return;
    };

    for zone in &entered {
        let Some((_, trigger, center)) = triggers.iter().find(|(entity, _, _)| entity == zone)
        else {
            continue;
        };
        match trigger.mode {
            AudioZoneTriggerMode::Once => {
                if state.played_once.insert(*zone) {
                    play_trigger(world, *zone, trigger, *center, false);
                }
            }
            AudioZoneTriggerMode::EveryEnter => {
                let last = state
                    .last_trigger
                    .get(zone)
                    .copied()
                    .unwrap_or(f64::NEG_INFINITY);
                if now - last >= trigger.cooldown.max(0.0) as f64 {
                    state.last_trigger.insert(*zone, now);
                    play_trigger(world, *zone, trigger, *center, false);
                }
            }
            AudioZoneTriggerMode::LoopWhileInside => {
                if state.playing_triggers.insert(*zone) {
                    play_trigger(world, *zone, trigger, *center, true);
                }
            }
        }
    }

    for zone in &exited {
        if state.playing_triggers.remove(zone)
            && let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>()
        {
            events.send(AudioEvent::Stop(*zone));
        }
    }

    let active_zones: HashSet<Entity> = zones.iter().map(|entry| entry.entity).collect();
    state
        .playing_triggers
        .retain(|zone| active_zones.contains(zone));
    state.played_once.retain(|zone| active_zones.contains(zone));
    state
        .last_trigger
        .retain(|zone, _| active_zones.contains(zone));

    state.listener_zones = matching;
    state.listener_zone = state.listener_zones.first().copied();
}

fn play_trigger(
    world: &World,
    zone: Entity,
    trigger: &AudioZoneTrigger,
    center: Point3<f32>,
    looping: bool,
) {
    let request = crate::AudioPlayRequest {
        clip: trigger.clip.clone(),
        entity: Some(zone),
        position: Some(center),
        bus: trigger.bus.clone(),
        settings: PlaybackSettings::new()
            .with_volume(trigger.volume)
            .with_looping(looping),
    };
    if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
        events.send(AudioEvent::Play(request));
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
    fn zones_publish_enter_events_for_the_listener() {
        let mut world = World::new();
        let camera = world.spawn_bundle((
            Position(Point3::new(0.0, 0.0, 0.0)),
            Rotation(Quaternion::new(1.0, 0.0, 0.0, 0.0)),
        ));
        world.insert_resource(ActiveCamera(camera));
        let zone = world.spawn_bundle((
            crate::AudioZone::new(crate::AudioZoneShape::Sphere { radius: 5.0 }),
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));

        world.insert_resource(AudioEngine::disabled());
        world.insert_resource(AudioSettings::new());
        world.insert_resource(AudioAssets::new());
        world.insert_resource(Events::<AudioEvent>::new());
        world.insert_resource(Events::<crate::AudioZoneEvent>::new());
        world.insert_resource(crate::AudioZoneState::default());
        world.insert_resource(AudioDiagnostics::default());

        let mut system = AudioSystem::new();
        system.run(&world, &mut Commands::new());

        let state = world
            .get_resource::<crate::AudioZoneState>()
            .expect("zone state");
        assert_eq!(state.listener_zone, Some(zone));
        let events = world
            .get_resource::<Events<crate::AudioZoneEvent>>()
            .expect("zone events");
        assert!(
            events
                .read()
                .any(|event| event.zone == zone && event.kind == crate::AudioZoneEventKind::Entered)
        );
    }

    fn zone_world() -> World {
        let mut world = World::new();
        world.insert_resource(AudioZoneState::default());
        world.insert_resource(Events::<AudioZoneEvent>::new());
        world.insert_resource(Events::<AudioEvent>::new());
        world
    }

    fn drain_zone_events(world: &World) -> Vec<AudioZoneEvent> {
        world
            .get_resource_mut::<Events<AudioZoneEvent>>()
            .expect("zone events")
            .drain()
            .collect()
    }

    fn drain_audio_events(world: &World) -> Vec<AudioEvent> {
        world
            .get_resource_mut::<Events<AudioEvent>>()
            .expect("audio events")
            .drain()
            .collect()
    }

    #[test]
    fn zone_transitions_emit_exactly_one_event() {
        let mut world = zone_world();
        let zone = world.spawn_bundle((
            AudioZone::new(crate::AudioZoneShape::Box {
                half_extents: cgmath::Vector3::new(2.0, 2.0, 2.0),
            }),
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));
        let inside = Point3::new(1.0, 0.0, 0.0);
        let outside = Point3::new(5.0, 0.0, 0.0);

        update_zones(&world, inside, 0.0);
        assert_eq!(
            drain_zone_events(&world),
            vec![AudioZoneEvent {
                zone,
                kind: AudioZoneEventKind::Entered,
            }]
        );

        update_zones(&world, inside, 0.1);
        assert!(drain_zone_events(&world).is_empty());

        update_zones(&world, outside, 0.2);
        assert_eq!(
            drain_zone_events(&world),
            vec![AudioZoneEvent {
                zone,
                kind: AudioZoneEventKind::Exited,
            }]
        );
    }

    #[test]
    fn rotated_zone_containment_uses_the_entity_rotation() {
        let mut world = zone_world();
        let rotation = Quaternion::from_axis_angle(
            cgmath::Vector3::unit_y(),
            Rad(std::f32::consts::FRAC_PI_2),
        );
        let zone = world.spawn_bundle((
            AudioZone::new(crate::AudioZoneShape::Box {
                half_extents: cgmath::Vector3::new(4.0, 1.0, 1.0),
            }),
            Position(Point3::new(0.0, 0.0, 0.0)),
            Rotation(rotation),
        ));
        let inside = Point3::new(0.0, 0.0, 0.0) + rotation * cgmath::Vector3::new(3.0, 0.0, 0.0);

        update_zones(&world, inside, 0.0);
        let state = world.get_resource::<AudioZoneState>().expect("zone state");
        assert_eq!(state.listener_zone, Some(zone));
    }

    #[test]
    fn once_trigger_plays_only_on_the_first_entry() {
        let mut world = zone_world();
        let mut trigger = AudioZoneTrigger::new("Audio/chime.wav");
        trigger.mode = AudioZoneTriggerMode::Once;
        let zone = world.spawn_bundle((
            AudioZone::new(crate::AudioZoneShape::Sphere { radius: 2.0 }),
            trigger,
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));
        let inside = Point3::new(0.0, 0.0, 0.0);
        let outside = Point3::new(5.0, 0.0, 0.0);

        update_zones(&world, inside, 0.0);
        let events = drain_audio_events(&world);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], AudioEvent::Play(request)
            if request.entity == Some(zone) && !request.settings.looping));

        update_zones(&world, outside, 0.1);
        drain_audio_events(&world);
        update_zones(&world, inside, 0.2);
        assert!(drain_audio_events(&world).is_empty());

        world.despawn_entity(&zone);
        update_zones(&world, outside, 0.3);
        let state = world.get_resource::<AudioZoneState>().expect("zone state");
        assert!(!state.played_once.contains(&zone));
    }

    #[test]
    fn every_enter_trigger_respects_its_cooldown() {
        let mut world = zone_world();
        let mut trigger = AudioZoneTrigger::new("Audio/chime.wav");
        trigger.mode = AudioZoneTriggerMode::EveryEnter;
        trigger.cooldown = 1.0;
        world.spawn_bundle((
            AudioZone::new(crate::AudioZoneShape::Sphere { radius: 2.0 }),
            trigger,
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));
        let inside = Point3::new(0.0, 0.0, 0.0);
        let outside = Point3::new(5.0, 0.0, 0.0);

        update_zones(&world, inside, 0.0);
        assert_eq!(drain_audio_events(&world).len(), 1);

        update_zones(&world, outside, 0.1);
        drain_audio_events(&world);
        update_zones(&world, inside, 0.2);
        assert!(drain_audio_events(&world).is_empty());

        update_zones(&world, outside, 0.3);
        drain_audio_events(&world);
        update_zones(&world, inside, 1.5);
        assert_eq!(drain_audio_events(&world).len(), 1);
    }

    #[test]
    fn looping_trigger_starts_and_stops_with_the_listener() {
        let mut world = zone_world();
        let mut trigger = AudioZoneTrigger::new("Audio/hum.wav");
        trigger.mode = AudioZoneTriggerMode::LoopWhileInside;
        let zone = world.spawn_bundle((
            AudioZone::new(crate::AudioZoneShape::Sphere { radius: 2.0 }),
            trigger,
            Position(Point3::new(0.0, 0.0, 0.0)),
        ));
        let inside = Point3::new(0.0, 0.0, 0.0);
        let outside = Point3::new(5.0, 0.0, 0.0);

        update_zones(&world, inside, 0.0);
        let events = drain_audio_events(&world);
        assert!(matches!(&events[0], AudioEvent::Play(request)
            if request.entity == Some(zone) && request.settings.looping));
        {
            let state = world.get_resource::<AudioZoneState>().expect("zone state");
            assert!(state.playing_triggers.contains(&zone));
        }

        update_zones(&world, outside, 0.1);
        let events = drain_audio_events(&world);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, AudioEvent::Stop(entity) if *entity == zone))
        );
        let state = world.get_resource::<AudioZoneState>().expect("zone state");
        assert!(!state.playing_triggers.contains(&zone));
    }

    #[test]
    fn isolation_and_audible_outside_control_muffling() {
        let mut world = World::new();
        let a = world.spawn_bundle(());
        let b = world.spawn_bundle(());
        let entry = |entity, isolation, audible_outside| {
            let mut zone = AudioZone::new(crate::AudioZoneShape::Sphere { radius: 1.0 });
            zone.isolation = isolation;
            zone.audible_outside = audible_outside;
            ZoneEntry {
                entity,
                zone,
                center: Point3::new(0.0, 0.0, 0.0),
                rotation: Quaternion::new(1.0, 0.0, 0.0, 0.0),
            }
        };
        let zones = vec![entry(a, 0.4, true), entry(b, 0.7, true)];

        assert_eq!(muffle_for(Some(a), None, &zones), 0.4);
        assert_eq!(muffle_for(Some(a), Some(a), &zones), 0.0);
        assert_eq!(muffle_for(Some(a), Some(b), &zones), 0.4);
        assert_eq!(muffle_for(None, Some(a), &zones), 0.0);

        let sealed = vec![entry(a, 0.4, false)];
        assert_eq!(muffle_for(Some(a), None, &sealed), 1.0);
        assert_eq!(muffle_for(Some(a), Some(a), &sealed), 0.0);
        assert_eq!(muffle_for(None, Some(a), &sealed), 1.0);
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
    #[test]
    fn system_syncs_decoded_clip_analysis_into_inspection() {
        let frames: Arc<[kira::Frame]> = (0..512)
            .map(|index| {
                let sample = (index as f32 / 8_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.25;
                kira::Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect::<Vec<_>>()
            .into();
        let data = kira::sound::static_sound::StaticSoundData {
            sample_rate: 8_000,
            frames,
            settings: kira::sound::static_sound::StaticSoundSettings::default(),
            slice: None,
        };
        let clip = crate::AudioClipHandle::new("Audio/system-inspection.wav");
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(clip.clone(), data);

        let mut world = World::new();
        world.insert_resource(AudioEngine::disabled());
        world.insert_resource(AudioSettings::new());
        world.insert_resource(assets);
        world.insert_resource(Events::<AudioEvent>::new());
        world.insert_resource(AudioDiagnostics::default());
        let mut inspection = crate::AudioInspection::new();
        inspection.set_preview(Some(clip.clone()));
        world.insert_resource(inspection);

        let mut system = AudioSystem::new();
        system.run(&world, &mut Commands::new());

        let inspection = world
            .get_resource::<crate::AudioInspection>()
            .expect("inspection");
        assert_eq!(
            inspection.preview().map(|clip| clip.path()),
            Some("Audio/system-inspection.wav")
        );
        assert!(inspection.state(&clip).is_some());
        assert!(inspection.analysis(&clip).is_some());
    }
}
