/// Distance attenuation curve for spatial sources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attenuation {
    /// Linear fade from full volume at `min_distance` to silence at
    /// `max_distance`.
    #[default]
    Linear,
    /// Fade that stays quiet for longer and drops near the source.
    EaseIn,
    /// Fade that drops quickly after `min_distance`.
    EaseOut,
    /// No distance attenuation; the source keeps its volume everywhere.
    None,
}

/// Playback configuration shared by retained sources and one-shot requests.
///
/// Volumes are linear amplitudes in `0.0..=1.0`. Distances are metres, matching
/// the rest of the engine.
#[derive(Clone, Debug)]
pub struct PlaybackSettings {
    /// Linear volume in `0.0..=1.0`.
    pub volume: f32,
    /// Speed and pitch multiplier. `1.0` is normal playback.
    pub playback_rate: f32,
    /// Whether the clip loops for as long as it is playing.
    pub looping: bool,
    /// Whether the source is positional. Non-spatial clips ignore the
    /// attenuation and distance fields.
    pub spatial: bool,
    /// Distance attenuation curve.
    pub attenuation: Attenuation,
    /// Distance at which a spatial source plays at full volume.
    pub min_distance: f32,
    /// Distance at which a spatial source becomes inaudible.
    pub max_distance: f32,
    /// Applies a distance-driven lowpass so far sources sound muffled.
    pub lowpass: bool,
    /// Left/right panning strength in `0.0..=1.0`. `0.0` keeps the source
    /// centred.
    pub spatialization_strength: f32,
    /// Shifts pitch based on the listener/source radial velocity.
    pub doppler: bool,
    /// Scales the radial velocity before computing the Doppler ratio.
    pub doppler_strength: f32,
    /// Speed of sound in metres per second (343 m/s in air).
    pub speed_of_sound: f32,
    /// Maximum playback-rate multiplier applied by Doppler.
    pub max_doppler_ratio: f32,
    /// Applies line-of-sight occlusion when a provider publishes a factor.
    pub occlusion: bool,
    /// Lowpass cutoff when fully occluded, in hertz.
    pub occlusion_lowpass: f32,
    /// Linear volume multiplier when fully occluded.
    pub occlusion_gain: f32,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            playback_rate: 1.0,
            looping: false,
            spatial: true,
            attenuation: Attenuation::Linear,
            min_distance: 1.0,
            max_distance: 100.0,
            lowpass: true,
            spatialization_strength: 1.0,
            doppler: false,
            doppler_strength: 1.0,
            speed_of_sound: 343.0,
            max_doppler_ratio: 2.0,
            occlusion: true,
            occlusion_lowpass: 800.0,
            occlusion_gain: 0.35,
        }
    }
}

impl PlaybackSettings {
    /// Creates settings at unity volume, normal speed, and spatial playback.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the linear volume.
    #[must_use]
    pub fn with_volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    /// Sets the playback rate.
    #[must_use]
    pub fn with_playback_rate(mut self, rate: f32) -> Self {
        self.playback_rate = rate;
        self
    }

    /// Enables or disables looping.
    #[must_use]
    pub fn with_looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }

    /// Enables or disables positional playback.
    #[must_use]
    pub fn with_spatial(mut self, spatial: bool) -> Self {
        self.spatial = spatial;
        self
    }

    /// Sets the full-volume and silent distances.
    #[must_use]
    pub fn with_distances(mut self, min_distance: f32, max_distance: f32) -> Self {
        self.min_distance = min_distance;
        self.max_distance = max_distance;
        self
    }

    /// Enables or disables the distance-driven lowpass.
    #[must_use]
    pub fn with_lowpass(mut self, lowpass: bool) -> Self {
        self.lowpass = lowpass;
        self
    }

    /// Sets the panning strength in `0.0..=1.0`.
    #[must_use]
    pub fn with_spatialization_strength(mut self, strength: f32) -> Self {
        self.spatialization_strength = strength;
        self
    }

    /// Enables or disables Doppler pitch shifting.
    #[must_use]
    pub fn with_doppler(mut self, doppler: bool) -> Self {
        self.doppler = doppler;
        self
    }

    /// Enables or disables line-of-sight occlusion.
    #[must_use]
    pub fn with_occlusion(mut self, occlusion: bool) -> Self {
        self.occlusion = occlusion;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_spatial_and_unity() {
        let settings = PlaybackSettings::default();
        assert_eq!(settings.volume, 1.0);
        assert_eq!(settings.playback_rate, 1.0);
        assert!(settings.spatial);
        assert!(!settings.looping);
        assert_eq!(settings.min_distance, 1.0);
        assert_eq!(settings.max_distance, 100.0);
    }

    #[test]
    fn builders_update_the_fields() {
        let settings = PlaybackSettings::new()
            .with_volume(0.4)
            .with_playback_rate(1.5)
            .with_looping(true)
            .with_spatial(false)
            .with_distances(2.0, 20.0)
            .with_lowpass(false)
            .with_spatialization_strength(0.5);
        assert_eq!(settings.volume, 0.4);
        assert_eq!(settings.playback_rate, 1.5);
        assert!(settings.looping);
        assert!(!settings.spatial);
        assert_eq!(settings.min_distance, 2.0);
        assert_eq!(settings.max_distance, 20.0);
        assert!(!settings.lowpass);
        assert_eq!(settings.spatialization_strength, 0.5);
        assert!(!settings.doppler);
        assert_eq!(settings.speed_of_sound, 343.0);
        assert_eq!(settings.max_doppler_ratio, 2.0);
        assert!(PlaybackSettings::new().with_doppler(true).doppler);
        assert!(settings.occlusion);
        assert_eq!(settings.occlusion_lowpass, 800.0);
        assert_eq!(settings.occlusion_gain, 0.35);
        assert!(!PlaybackSettings::new().with_occlusion(false).occlusion);
    }
}
