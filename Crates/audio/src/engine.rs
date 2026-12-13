use glam::{Quat, Vec3};
use hashbrown::HashMap;
use kira::{
    AudioManager, AudioManagerSettings, Decibels, Tween,
    backend::DefaultBackend,
    listener::ListenerHandle,
    track::{TrackBuilder, TrackHandle},
};

use crate::{AudioBusId, AudioDiagnostics, AudioError, AudioSettings, AudioStatus};

struct Bus {
    track: TrackHandle,
    volume: f32,
}

/// Owns the output device and the mixer.
///
/// The engine is stored as an ECS resource by [`AudioModule`]. It is
/// deliberately thin: gameplay talks to it through the audio events and
/// components in later layers, while this type owns the Kira manager, the
/// primary listener, and the named mixer buses.
///
/// [`AudioModule`]: crate::AudioModule
pub struct AudioEngine {
    manager: Option<AudioManager<DefaultBackend>>,
    /// Kept alive for the lifetime of the engine; dropping it removes the
    /// listener from the mixer.
    listener: Option<ListenerHandle>,
    buses: HashMap<AudioBusId, Bus>,
    status: AudioStatus,
    master_volume: f32,
    muted: bool,
    applied_master: Option<f32>,
}

impl AudioEngine {
    /// Opens the default output device and creates the built-in buses.
    ///
    /// A missing device is not an error: the engine reports
    /// [`AudioStatus::Unavailable`] and commands become no-ops.
    pub fn new(settings: &AudioSettings) -> Self {
        let mut engine = Self {
            manager: None,
            listener: None,
            buses: HashMap::new(),
            status: AudioStatus::Disabled,
            master_volume: settings.master_volume(),
            muted: settings.is_muted(),
            applied_master: None,
        };

        match AudioManager::<DefaultBackend>::new(AudioManagerSettings::default()) {
            Ok(mut manager) => {
                match manager.add_listener(Vec3::ZERO, Quat::IDENTITY) {
                    Ok(listener) => engine.listener = Some(listener),
                    Err(error) => {
                        log::warn!("Could not create the audio listener: {error}");
                    }
                }
                engine.manager = Some(manager);
                engine.status = AudioStatus::Active;
                engine.apply_master_volume();

                for bus in [
                    AudioBusId::Music,
                    AudioBusId::Sfx,
                    AudioBusId::Ui,
                    AudioBusId::Ambient,
                    AudioBusId::Voice,
                ] {
                    if let Err(error) = engine.ensure_bus(&bus) {
                        log::warn!("Could not create audio bus '{}': {error}", bus.name());
                    }
                }

                log::info!("Audio backend started");
            }
            Err(error) => {
                let reason = error.to_string();
                log::warn!("Audio backend unavailable: {reason}");
                engine.status = AudioStatus::Unavailable { reason };
            }
        }

        engine
    }

    /// Creates an engine without opening a device.
    ///
    /// Useful for headless tests and for modules that intentionally run without
    /// audio.
    pub fn disabled() -> Self {
        Self {
            manager: None,
            listener: None,
            buses: HashMap::new(),
            status: AudioStatus::Disabled,
            master_volume: 1.0,
            muted: false,
            applied_master: None,
        }
    }

    /// Returns the current backend state.
    pub fn status(&self) -> &AudioStatus {
        &self.status
    }

    /// Returns whether the mixer is running.
    pub fn is_active(&self) -> bool {
        self.status.is_active()
    }

    /// Returns the configured master volume, before muting is applied.
    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    /// Sets the master volume. Values are clamped to `0.0..=1.0`.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
        self.apply_master_volume();
    }

    /// Returns whether the output is muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Mutes or unmutes the mixer without discarding the master volume.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_master_volume();
    }

    /// Returns the volume of a bus, or `None` when it has not been created.
    pub fn bus_volume(&self, bus: &AudioBusId) -> Option<f32> {
        if *bus == AudioBusId::Master {
            return Some(self.master_volume);
        }
        self.buses.get(bus).map(|bus| bus.volume)
    }

    /// Iterates the sub-bus volumes. The master bus is excluded.
    pub fn bus_volumes(&self) -> impl Iterator<Item = (&AudioBusId, f32)> {
        self.buses.iter().map(|(id, bus)| (id, bus.volume))
    }

    /// Sets a bus volume, creating a custom bus on first use.
    ///
    /// Values are clamped to `0.0..=1.0`. On a disabled or unavailable engine
    /// this is a no-op and returns `Ok(())`, so gameplay code does not need to
    /// branch on the backend state.
    pub fn set_bus_volume(
        &mut self,
        bus: impl Into<AudioBusId>,
        volume: f32,
    ) -> Result<(), AudioError> {
        let bus = bus.into();
        let volume = volume.clamp(0.0, 1.0);

        if bus == AudioBusId::Master {
            self.master_volume = volume;
            self.apply_master_volume();
            return Ok(());
        }

        self.ensure_bus(&bus)?;
        if let Some(entry) = self.buses.get_mut(&bus) {
            entry
                .track
                .set_volume(amplitude_to_decibels(volume), Tween::default());
            entry.volume = volume;
        }
        Ok(())
    }

    /// Applies an [`AudioSettings`] snapshot to the mixer.
    pub fn apply_settings(&mut self, settings: &AudioSettings) {
        self.master_volume = settings.master_volume();
        self.muted = settings.is_muted();
        self.apply_master_volume();
    }

    /// Builds a diagnostics snapshot for the debug UI.
    pub fn diagnostics(&mut self) -> AudioDiagnostics {
        let mut diagnostics = AudioDiagnostics::default();
        self.write_diagnostics(&mut diagnostics);
        diagnostics
    }

    /// Refreshes an existing diagnostics snapshot without reallocating its bus
    /// list.
    pub fn write_diagnostics(&mut self, diagnostics: &mut AudioDiagnostics) {
        let mut active_voices = 0;
        let mut bus_count = 0;

        if let Some(manager) = self.manager.as_mut() {
            active_voices += manager.main_track().num_sounds();
            bus_count += 1;
        }
        for bus in self.buses.values() {
            active_voices += bus.track.num_sounds();
            bus_count += 1;
        }

        diagnostics.status = self.status.clone();
        diagnostics.master_volume = self.effective_master_volume();
        diagnostics.bus_count = bus_count;
        diagnostics.listener = self.listener.is_some();
        diagnostics.active_voices = active_voices;
        diagnostics.bus_volumes.clear();
        diagnostics
            .bus_volumes
            .extend(self.buses.iter().map(|(id, bus)| (id.clone(), bus.volume)));
    }

    fn effective_master_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.master_volume }
    }

    fn apply_master_volume(&mut self) {
        let effective = self.effective_master_volume();
        if self.applied_master == Some(effective) {
            return;
        }
        if let Some(manager) = self.manager.as_mut() {
            manager
                .main_track()
                .set_volume(amplitude_to_decibels(effective), Tween::default());
            self.applied_master = Some(effective);
        }
    }

    fn ensure_bus(&mut self, bus: &AudioBusId) -> Result<(), AudioError> {
        if *bus == AudioBusId::Master || self.buses.contains_key(bus) {
            return Ok(());
        }

        let Some(manager) = self.manager.as_mut() else {
            return Ok(());
        };

        match manager.add_sub_track(TrackBuilder::new()) {
            Ok(mut track) => {
                track.set_volume(amplitude_to_decibels(1.0), Tween::default());
                self.buses.insert(bus.clone(), Bus { track, volume: 1.0 });
                Ok(())
            }
            Err(error) => Err(AudioError::ResourceLimit(error.to_string())),
        }
    }
}

/// Converts a linear amplitude in `0.0..=1.0` to decibels.
///
/// Kira interprets raw `f32` volumes as decibels, so every engine volume goes
/// through this conversion. Zero maps to [`Decibels::SILENCE`].
fn amplitude_to_decibels(amplitude: f32) -> Decibels {
    if amplitude <= 0.0 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * amplitude.log10())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_volumes_convert_to_decibels() {
        assert_eq!(amplitude_to_decibels(1.0), Decibels::IDENTITY);
        assert_eq!(amplitude_to_decibels(0.0), Decibels::SILENCE);
        assert!((amplitude_to_decibels(0.5).0 - -6.020_6).abs() < 0.001);
    }

    #[test]
    fn disabled_engine_accepts_commands_without_a_device() {
        let mut engine = AudioEngine::disabled();
        assert_eq!(*engine.status(), AudioStatus::Disabled);
        assert!(!engine.is_active());

        engine.set_master_volume(0.25);
        engine.set_muted(true);
        assert_eq!(engine.master_volume(), 0.25);
        assert!(engine.is_muted());
        assert!(engine.set_bus_volume(AudioBusId::Music, 0.5).is_ok());
        assert!(engine.set_bus_volume("custom", 2.0).is_ok());
        assert_eq!(engine.bus_volume(&AudioBusId::Master), Some(0.25));

        let diagnostics = engine.diagnostics();
        assert_eq!(diagnostics.status, AudioStatus::Disabled);
        assert_eq!(diagnostics.master_volume, 0.0);
        assert_eq!(diagnostics.bus_count, 0);
        assert_eq!(diagnostics.active_voices, 0);
        assert!(diagnostics.bus_volumes.is_empty());
    }

    #[test]
    fn disabled_engine_applies_settings() {
        let mut engine = AudioEngine::disabled();
        let mut settings = AudioSettings::new();
        settings.set_master_volume(0.75);
        engine.apply_settings(&settings);
        assert_eq!(engine.master_volume(), 0.75);
        assert_eq!(engine.diagnostics().master_volume, 0.75);
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn opens_the_default_device() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(
            engine.is_active(),
            "expected an active backend, got {:?}",
            engine.status()
        );

        let diagnostics = engine.diagnostics();
        assert!(diagnostics.listener);
        assert!(diagnostics.bus_count >= 6);

        engine
            .set_bus_volume(AudioBusId::Music, 0.5)
            .expect("music bus");
        assert_eq!(engine.bus_volume(&AudioBusId::Music), Some(0.5));

        let diagnostics = engine.diagnostics();
        assert!(
            diagnostics.bus_volumes.iter().any(
                |(id, volume)| *id == AudioBusId::Music && (*volume - 0.5).abs() < f32::EPSILON
            )
        );
    }
}
