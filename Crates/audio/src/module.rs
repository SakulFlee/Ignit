use ignit_app::Module;
use ignit_ecs::{Events, System, World};
use wgpu::{Device, Queue};

use crate::{
    AudioAssets, AudioDiagnostics, AudioEngine, AudioEvent, AudioInspection, AudioOcclusionFactor,
    AudioPlayback, AudioSettings, AudioSystem, AudioZoneEvent, AudioZoneState,
};

/// Installs the audio backend, its resources, and the audio system.
///
/// ```text
/// App::new()
///     .add_module(MyGame)
///     .add_module(AudioModule::new())
///     .liftoff(event_loop, settings)
/// ```
///
/// Register audio after the modules that move the listener and emitters.
#[derive(Debug, Clone)]
pub struct AudioModule {
    settings: AudioSettings,
    start_backend: bool,
}

impl Default for AudioModule {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioModule {
    /// Creates a module that opens the default output device.
    pub fn new() -> Self {
        Self {
            settings: AudioSettings::default(),
            start_backend: true,
        }
    }

    /// Creates a module without opening a device.
    ///
    /// Every audio command becomes a no-op. This is useful for headless tests
    /// and for builds that intentionally run without output hardware.
    pub fn disabled() -> Self {
        Self {
            settings: AudioSettings::default(),
            start_backend: false,
        }
    }

    /// Overrides the initial mixer settings.
    pub fn with_settings(mut self, settings: AudioSettings) -> Self {
        self.settings = settings;
        self
    }
}

impl Module for AudioModule {
    fn setup(&self, ecs: &mut World, _device: &Device, _queue: &Queue) -> Vec<Box<dyn System>> {
        let engine = if self.start_backend {
            AudioEngine::new(&self.settings)
        } else {
            AudioEngine::disabled()
        };

        match engine.status() {
            crate::AudioStatus::Active => log::info!("Audio backend ready"),
            crate::AudioStatus::Disabled => log::info!("Audio backend disabled"),
            crate::AudioStatus::Unavailable { reason } => {
                log::warn!("Audio backend unavailable: {reason}");
            }
        }

        install(ecs, engine, self.settings.clone());
        vec![Box::new(AudioSystem::new())]
    }
}

/// Installs the audio resources without opening a device.
///
/// Kept separate from [`AudioModule::setup`] so tests can exercise the resource
/// wiring without a GPU device.
pub(crate) fn install(ecs: &mut World, engine: AudioEngine, settings: AudioSettings) {
    ecs.insert_resource(engine);
    ecs.insert_resource(settings);
    ecs.insert_resource(AudioAssets::new());
    ecs.insert_resource(AudioInspection::new());
    ecs.insert_resource(Events::<AudioEvent>::new());
    ecs.insert_resource(Events::<AudioZoneEvent>::new());
    ecs.insert_resource(AudioZoneState::default());
    ecs.insert_resource(AudioDiagnostics::default());

    // Register the AudioPlayback store before the first frame so the system
    // can attach snapshots without waiting for an entity to spawn with it.
    let probe = ecs.spawn_bundle((AudioPlayback::default(), AudioOcclusionFactor::default()));
    ecs.despawn_entity(&probe);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_inserts_the_audio_resources() {
        let mut world = World::new();
        install(
            &mut world,
            AudioEngine::disabled(),
            AudioSettings::default(),
        );

        assert!(world.get_resource::<AudioEngine>().is_some());
        assert!(world.get_resource::<AudioSettings>().is_some());
        assert!(world.get_resource::<AudioAssets>().is_some());
        assert!(world.get_resource::<AudioInspection>().is_some());
        assert!(world.get_resource::<Events<AudioEvent>>().is_some());
        assert!(world.get_resource::<AudioDiagnostics>().is_some());
    }
}
