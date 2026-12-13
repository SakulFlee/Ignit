use crate::AudioStatus;

/// Snapshot of the audio backend, refreshed every frame by `AudioSystem`.
#[derive(Clone, Debug)]
pub struct AudioDiagnostics {
    /// Backend state. Audio commands are no-ops unless this is
    /// [`AudioStatus::Active`].
    pub status: AudioStatus,
    /// Master volume currently applied to the mixer, including muting.
    pub master_volume: f32,
    /// Number of mixer tracks, including the master track.
    pub bus_count: usize,
    /// Whether the primary listener exists in the mixer.
    pub listener: bool,
    /// Current sub-bus volumes. The master volume is in [`Self::master_volume`].
    pub bus_volumes: Vec<(crate::AudioBusId, f32)>,
    /// Sounds currently playing across the master and sub-tracks.
    pub active_voices: usize,
    /// One-shot voices rejected because a track was full.
    pub dropped_voices: u64,
    /// Clips decoded and cached.
    pub loaded_clips: usize,
    /// Clips that failed to decode or load.
    pub failed_clips: usize,
}

impl Default for AudioDiagnostics {
    fn default() -> Self {
        Self {
            status: AudioStatus::default(),
            master_volume: 1.0,
            bus_count: 0,
            listener: false,
            bus_volumes: Vec::new(),
            active_voices: 0,
            dropped_voices: 0,
            loaded_clips: 0,
            failed_clips: 0,
        }
    }
}
