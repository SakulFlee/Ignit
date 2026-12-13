/// Global mixer settings, stored as an ECS resource.
///
/// Volumes are linear amplitudes in `0.0..=1.0`; they are clamped on assignment.
#[derive(Clone, Debug)]
pub struct AudioSettings {
    master_volume: f32,
    muted: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,
            muted: false,
        }
    }
}

impl AudioSettings {
    /// Creates settings at unity volume.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the configured master volume before muting is applied.
    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    /// Sets the master volume. Values are clamped to `0.0..=1.0`.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
    }

    /// Returns whether the output is muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Mutes or unmutes the output without discarding the master volume.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Returns the volume the mixer should apply, accounting for muting.
    pub fn effective_master_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.master_volume }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_are_clamped() {
        let mut settings = AudioSettings::new();
        settings.set_master_volume(-1.0);
        assert_eq!(settings.master_volume(), 0.0);
        settings.set_master_volume(4.0);
        assert_eq!(settings.master_volume(), 1.0);
    }

    #[test]
    fn muting_preserves_the_configured_volume() {
        let mut settings = AudioSettings::new();
        settings.set_master_volume(0.4);
        settings.set_muted(true);
        assert_eq!(settings.effective_master_volume(), 0.0);
        settings.set_muted(false);
        assert_eq!(settings.effective_master_volume(), 0.4);
    }
}
