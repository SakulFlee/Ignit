//! Project Explorer audio preview state and playback event helpers.
//!
//! Audio asset cards toggle a single looping preview on the `Ui` mixer bus.
//! The preview is retained on its own ECS entity so replacing or stopping it
//! can target that entity with [`AudioEvent::Stop`] before the entity is
//! despawned. The state machine is independent of the audio backend, so the
//! transitions stay deterministic and testable without an output device.

use ignit_audio::{
    AudioBusId, AudioClipHandle, AudioEvent, AudioInspection, AudioPlayRequest, PlaybackSettings,
};
use ignit_ecs::{Entity, Events, World};

/// An active Project Explorer audio preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPreview {
    /// Logical asset path relative to the `Assets/` root.
    pub path: String,
    /// Entity targeted by the preview's audio events.
    pub entity: Entity,
}

/// State of the single active Project Explorer audio preview.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioPreviewState {
    active: Option<AudioPreview>,
}

impl AudioPreviewState {
    /// Returns the active preview, if one is playing.
    pub fn active(&self) -> Option<&AudioPreview> {
        self.active.as_ref()
    }

    /// Returns the logical path of the active preview.
    pub fn active_path(&self) -> Option<&str> {
        self.active.as_ref().map(|preview| preview.path.as_str())
    }

    /// Returns whether `path` is the active preview.
    pub fn is_playing(&self, path: &str) -> bool {
        self.active_path() == Some(path)
    }

    /// Starts a preview on `entity`, returning the preview it replaced.
    pub fn start(&mut self, path: impl Into<String>, entity: Entity) -> Option<AudioPreview> {
        self.active.replace(AudioPreview {
            path: path.into(),
            entity,
        })
    }

    /// Stops the active preview and returns it.
    pub fn stop(&mut self) -> Option<AudioPreview> {
        self.active.take()
    }

    /// Stops the active preview when its path matches `predicate`.
    pub fn stop_if(&mut self, predicate: impl FnOnce(&str) -> bool) -> Option<AudioPreview> {
        if self
            .active
            .as_ref()
            .is_some_and(|preview| predicate(preview.path.as_str()))
        {
            self.active.take()
        } else {
            None
        }
    }
}

/// Builds the looping, non-spatial preview request on the UI bus.
pub(crate) fn preview_play_request(path: &str, entity: Entity) -> AudioPlayRequest {
    AudioPlayRequest::new(path)
        .on_entity(entity)
        .on_bus(AudioBusId::Ui)
        .with_settings(
            PlaybackSettings::new()
                .with_spatial(false)
                .with_looping(true),
        )
}

/// Whether the world has the [`Events<AudioEvent>`] resource installed by
/// `ignit_audio::AudioModule`.
pub(crate) fn audio_events_available(world: &World) -> bool {
    world.get_resource::<Events<AudioEvent>>().is_some()
}

/// Publishes or clears the previewed clip in the shared [`AudioInspection`]
/// resource installed by `AudioModule`.
pub(crate) fn set_inspection_preview(world: &mut World, path: Option<&str>) {
    let Some(mut inspection) = world.get_resource_mut::<AudioInspection>() else {
        return;
    };
    inspection.set_preview(path.map(AudioClipHandle::new));
}

/// Sends a [`AudioEvent::Play`] request for `path` on `entity`.
pub(crate) fn send_preview_play(world: &World, path: &str, entity: Entity) -> bool {
    let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() else {
        return false;
    };
    events.send(AudioEvent::Play(preview_play_request(path, entity)));
    true
}

/// Sends [`AudioEvent::Stop`] for a preview entity.
pub(crate) fn send_preview_stop(world: &World, entity: Entity) {
    if let Some(mut events) = world.get_resource_mut::<Events<AudioEvent>>() {
        events.send(AudioEvent::Stop(entity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starting_replaces_previous_preview_and_stops_by_path() {
        let mut state = AudioPreviewState::default();
        let first = Entity::new(1, 0);
        let second = Entity::new(2, 0);
        assert!(state.active().is_none());
        assert!(!state.is_playing("Audio/room.ogg"));

        assert_eq!(state.start("Audio/room.ogg", first), None);
        assert_eq!(state.active_path(), Some("Audio/room.ogg"));
        assert!(state.is_playing("Audio/room.ogg"));
        assert_eq!(
            state.start("Audio/chime.wav", second),
            Some(AudioPreview {
                path: "Audio/room.ogg".to_string(),
                entity: first,
            })
        );
        assert_eq!(state.active_path(), Some("Audio/chime.wav"));
        assert!(!state.is_playing("Audio/room.ogg"));

        assert_eq!(state.stop_if(|path| path == "Audio/room.ogg"), None);
        assert_eq!(state.active_path(), Some("Audio/chime.wav"));
        assert_eq!(
            state.stop_if(|path| path == "Audio/chime.wav"),
            Some(AudioPreview {
                path: "Audio/chime.wav".to_string(),
                entity: second,
            })
        );
        assert!(state.active().is_none());
    }

    #[test]
    fn preview_request_uses_entity_ui_bus_and_looping_non_spatial_settings() {
        let entity = Entity::new(7, 2);
        let request = preview_play_request("Audio/room.wav", entity);
        assert_eq!(request.clip.path(), "Audio/room.wav");
        assert_eq!(request.entity, Some(entity));
        assert_eq!(request.bus, AudioBusId::Ui);
        assert!(request.settings.looping);
        assert!(!request.settings.spatial);
        assert_eq!(request.position, None);
    }

    #[test]
    fn sends_preview_events_only_when_audio_events_resource_exists() {
        let mut world = World::new();
        let entity = Entity::new(0, 0);
        assert!(!audio_events_available(&world));
        assert!(!send_preview_play(&world, "Audio/room.wav", entity));
        send_preview_stop(&world, entity);

        world.insert_resource(Events::<AudioEvent>::new());
        assert!(audio_events_available(&world));
        assert!(send_preview_play(&world, "Audio/room.wav", entity));
        send_preview_stop(&world, entity);
        let events: Vec<AudioEvent> = world
            .get_resource_mut::<Events<AudioEvent>>()
            .expect("audio events")
            .read()
            .cloned()
            .collect();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            AudioEvent::Play(request)
                if request.clip.path() == "Audio/room.wav"
                    && request.entity == Some(entity)
                    && request.bus == AudioBusId::Ui
        ));
        assert!(matches!(&events[1], AudioEvent::Stop(target) if *target == entity));
    }
}
