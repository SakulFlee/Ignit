use ignit_ecs::{Commands, ComponentAccess, System, World};

use crate::{AudioDiagnostics, AudioEngine, AudioSettings};

/// Applies [`AudioSettings`] to the mixer and refreshes [`AudioDiagnostics`].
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

        if let Some(mut diagnostics) = world.get_resource_mut::<AudioDiagnostics>() {
            engine.write_diagnostics(&mut diagnostics);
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
    }
}
