use ignit_ecs::{Commands, ComponentAccess, Events, System, World};

use crate::{AudioAssets, AudioDiagnostics, AudioEngine, AudioEvent, AudioSettings};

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
        engine.tick();

        if let Some(mut diagnostics) = world.get_resource_mut::<AudioDiagnostics>() {
            engine.write_diagnostics(&mut diagnostics);
            diagnostics.loaded_clips = assets.loaded_count();
            diagnostics.failed_clips = assets.failed_count();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
