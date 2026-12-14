use crate::{AudioBusId, AudioClipHandle, PlaybackSettings};

/// Marks an entity as the primary listener.
///
/// When no enabled `AudioListener` exists, the audio system falls back to the
/// `ActiveCamera` entity, and then to the world origin. The listener pose is
/// read from the entity's `Position` and `Rotation` components.
#[derive(Clone, Debug)]
pub struct AudioListener {
    /// Disabled listeners are ignored.
    pub enabled: bool,
}

impl Default for AudioListener {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl AudioListener {
    /// Creates an enabled listener marker.
    pub fn new() -> Self {
        Self::default()
    }
}

/// A retained positional or non-spatial sound source.
///
/// The emitter position comes from the entity's `Position` component. Without
/// one, the source plays on its bus without spatialization.
#[derive(Clone, Debug)]
pub struct AudioSource {
    /// Clip to play.
    pub clip: AudioClipHandle,
    /// Mixer bus for the source.
    pub bus: AudioBusId,
    /// Volume, looping, distances, and spatialization settings.
    pub settings: PlaybackSettings,
    /// Start playback as soon as the clip is decoded.
    pub autoplay: bool,
}

impl AudioSource {
    /// Creates a looping `Sfx` source that starts automatically.
    pub fn new(clip: impl Into<AudioClipHandle>) -> Self {
        Self {
            clip: clip.into(),
            bus: AudioBusId::Sfx,
            settings: PlaybackSettings::default(),
            autoplay: true,
        }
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

    /// Sets whether playback starts automatically.
    #[must_use]
    pub fn with_autoplay(mut self, autoplay: bool) -> Self {
        self.autoplay = autoplay;
        self
    }
}

/// Line-of-sight factor written by a physics occlusion provider.
///
/// `1.0` means clear line of sight and `0.0` means fully blocked. The audio
/// system smooths the value before applying volume and lowpass changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioOcclusionFactor(pub f32);

impl Default for AudioOcclusionFactor {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Coarse playback state exposed to gameplay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioPlaybackState {
    /// The voice is advancing.
    Playing,
    /// The voice is paused.
    Paused,
    /// There is no active voice.
    #[default]
    Stopped,
}

/// Per-entity playback snapshot written by the audio system.
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioPlayback {
    /// Current playback state.
    pub state: AudioPlaybackState,
    /// Playback position in seconds.
    pub position: f64,
    /// Clip duration in seconds.
    pub duration: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occlusion_defaults_to_clear() {
        assert_eq!(AudioOcclusionFactor::default().0, 1.0);
    }

    #[test]
    fn source_defaults_are_looping_sfx() {
        let source = AudioSource::new("Audio/ambience.wav");
        assert_eq!(source.bus, AudioBusId::Sfx);
        assert!(source.autoplay);
        assert!(source.settings.spatial);
    }

    #[test]
    fn source_builders_update_the_fields() {
        let source = AudioSource::new("Audio/ambience.wav")
            .on_bus(AudioBusId::Ambient)
            .with_settings(PlaybackSettings::new().with_looping(true))
            .with_autoplay(false);
        assert_eq!(source.bus, AudioBusId::Ambient);
        assert!(source.settings.looping);
        assert!(!source.autoplay);
    }
}
