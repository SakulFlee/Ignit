use cgmath::Point3;
use ignit_ecs::Entity;

use crate::{AudioBusId, AudioClipHandle, PlaybackSettings};

/// A request to start a clip.
///
/// With `entity: Some(..)` the playback is retained and can be controlled by
/// later entity-targeted events. Without an entity it is a one-shot that
/// removes itself when the sound ends.
#[derive(Clone, Debug)]
pub struct AudioPlayRequest {
    /// Clip to play.
    pub clip: AudioClipHandle,
    /// Attach the playback to this entity for later control.
    pub entity: Option<Entity>,
    /// World position for positional playback. `None` plays on the bus without
    /// spatialization.
    pub position: Option<Point3<f32>>,
    /// Mixer bus for the sound.
    pub bus: AudioBusId,
    /// Volume, looping, distances, and spatialization settings.
    pub settings: PlaybackSettings,
}

impl AudioPlayRequest {
    /// Creates a request for a clip on the `Sfx` bus.
    pub fn new(clip: impl Into<AudioClipHandle>) -> Self {
        Self {
            clip: clip.into(),
            entity: None,
            position: None,
            bus: AudioBusId::Sfx,
            settings: PlaybackSettings::default(),
        }
    }

    /// Retains the playback on an entity.
    #[must_use]
    pub fn on_entity(mut self, entity: Entity) -> Self {
        self.entity = Some(entity);
        self
    }

    /// Places the playback in world space.
    #[must_use]
    pub fn at(mut self, position: Point3<f32>) -> Self {
        self.position = Some(position);
        self.settings.spatial = true;
        self
    }

    /// Overrides the mixer bus.
    #[must_use]
    pub fn on_bus(mut self, bus: impl Into<AudioBusId>) -> Self {
        self.bus = bus.into();
        self
    }

    /// Overrides the playback settings.
    #[must_use]
    pub fn with_settings(mut self, settings: PlaybackSettings) -> Self {
        self.settings = settings;
        self
    }
}

/// Commands accepted by the audio system.
#[derive(Clone, Debug)]
pub enum AudioEvent {
    /// Start a clip immediately or as soon as it finishes decoding.
    Play(AudioPlayRequest),
    /// Pause a retained playback.
    Pause(Entity),
    /// Resume a paused retained playback.
    Resume(Entity),
    /// Stop a retained playback and release its voice.
    Stop(Entity),
    /// Enable or disable looping on a retained playback without restarting it.
    SetLooping {
        /// Target entity.
        entity: Entity,
        /// Whether the sound should loop.
        looping: bool,
    },
    /// Seek a retained playback to a position in seconds.
    Seek {
        /// Target entity.
        entity: Entity,
        /// Position in seconds.
        position: f64,
    },
    /// Change a retained playback's linear volume.
    SetVolume {
        /// Target entity.
        entity: Entity,
        /// Linear volume in `0.0..=1.0`.
        volume: f32,
        /// Optional fade duration in seconds.
        fade: Option<f32>,
    },
    /// Change a retained playback's speed and pitch.
    SetPlaybackRate {
        /// Target entity.
        entity: Entity,
        /// Rate multiplier.
        rate: f32,
        /// Optional fade duration in seconds.
        fade: Option<f32>,
    },
    /// Change a mixer bus volume.
    SetBusVolume {
        /// Target bus.
        bus: AudioBusId,
        /// Linear volume in `0.0..=1.0`.
        volume: f32,
        /// Optional fade duration in seconds.
        fade: Option<f32>,
    },
    /// Fade a retained playback out and stop it.
    FadeOut {
        /// Target entity.
        entity: Entity,
        /// Fade duration in seconds.
        duration: f32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_builders_are_chainable() {
        let request = AudioPlayRequest::new("Audio/click.wav")
            .on_bus(AudioBusId::Ui)
            .at(Point3::new(1.0, 2.0, 3.0))
            .with_settings(PlaybackSettings::new().with_volume(0.5));
        assert_eq!(request.bus, AudioBusId::Ui);
        assert!(request.settings.spatial);
        assert_eq!(request.settings.volume, 0.5);
        assert_eq!(request.position, Some(Point3::new(1.0, 2.0, 3.0)));
    }
}
