//! Time-of-day animation for dynamic generated skies.

use ignit_ecs::{ComponentAccess, FunctionSystem, FunctionSystemMetadata, System, World};
use ignit_ecs_bridge::{
    CloudSettings, DeltaTime, EnvironmentDescriptorLast, EnvironmentDescriptorResource, SkyClock,
};

/// Full sky regeneration is expensive, so the descriptor changes at ~30 Hz.
const UPDATE_INTERVAL: f32 = 1.0 / 30.0;

/// Per-system scheduling and last-queued state for the sky clock.
struct SkySystemState {
    accumulator: f32,
    last_queued: Option<[u32; 4]>,
}

impl Default for SkySystemState {
    fn default() -> Self {
        Self {
            accumulator: UPDATE_INTERVAL,
            last_queued: None,
        }
    }
}

/// Builds the sky-clock system with its resource access declaration.
pub fn sky_system() -> Box<dyn System> {
    let mut state = SkySystemState::default();
    Box::new(FunctionSystem::new(
        FunctionSystemMetadata {
            name: "sys_animate_sky",
            access: ComponentAccess::new()
                .reads::<DeltaTime>()
                .reads::<EnvironmentDescriptorLast>()
                .reads::<CloudSettings>()
                .writes::<SkyClock>()
                .writes::<EnvironmentDescriptorResource>(),
        },
        Box::new(move |world, _commands| step(world, &mut state)),
    ))
}

fn step(world: &World, state: &mut SkySystemState) {
    let Some(delta) = world.get_resource::<DeltaTime>() else {
        return;
    };
    let Some(mut clock) = world.get_resource_mut::<SkyClock>() else {
        return;
    };
    let Some(last) = world.get_resource::<EnvironmentDescriptorLast>() else {
        return;
    };
    if last.dynamic_sky_time().is_none() {
        return;
    }

    let clouds = world
        .get_resource::<CloudSettings>()
        .filter(|settings| settings.mode == ignit_ecs_bridge::CloudMode::Volume)
        .map(|settings| settings.layer);
    if !clock.paused {
        let dt = delta.0 as f32;
        clock.hours = (clock.hours + dt * clock.speed).rem_euclid(24.0);
        if let Some(clouds) = clouds {
            let wind = clouds.wind_velocity();
            clock.cloud_drift[0] += wind[0] * dt;
            clock.cloud_drift[1] += wind[1] * dt;
        }
    }

    state.accumulator += delta.0 as f32;
    if state.accumulator < UPDATE_INTERVAL {
        return;
    }
    state.accumulator %= UPDATE_INTERVAL;

    let (hours, azimuth) = (clock.hours, clock.azimuth);
    let cloud_drift = clock.cloud_drift;
    drop(clock);

    // Do not queue an identical descriptor when the clock is paused, the
    // speed is zero, or wind is frozen. This keeps the expensive diffuse bake
    // out of idle frames while still pushing manual edits immediately.
    let key = [
        hours.to_bits(),
        azimuth.to_bits(),
        cloud_drift[0].to_bits(),
        cloud_drift[1].to_bits(),
    ];
    if state.last_queued == Some(key) {
        return;
    }

    let Some(descriptor) = last.with_dynamic_sky_time(hours, azimuth) else {
        return;
    };
    state.last_queued = Some(key);
    if let Some(mut queued) = world.get_resource_mut::<EnvironmentDescriptorResource>() {
        queued.0 = Some(descriptor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ignit_world_environment::{
        CloudLayerParameters, GeneratedSkyParameters, SunPosition, WorldEnvironmentDescriptor,
    };

    fn dynamic_sky(hours: f32) -> EnvironmentDescriptorLast {
        EnvironmentDescriptorLast(Some(WorldEnvironmentDescriptor::Generated {
            cube_face_size: 32,
            sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
            custom_specular_mip_level_count: None,
            parameters: Some(GeneratedSkyParameters {
                sun_position: SunPosition::TimeOfDay { hours },
                sun_azimuth: 0.0,
                ..GeneratedSkyParameters::default()
            }),
            dynamic: true,
        }))
    }

    fn dynamic_sky_with_wind(hours: f32, _wind_speed: f32) -> EnvironmentDescriptorLast {
        EnvironmentDescriptorLast(Some(WorldEnvironmentDescriptor::Generated {
            cube_face_size: 32,
            sampling_type: WorldEnvironmentDescriptor::DEFAULT_SAMPLING_TYPE,
            custom_specular_mip_level_count: None,
            parameters: Some(GeneratedSkyParameters {
                sun_position: SunPosition::TimeOfDay { hours },
                sun_azimuth: 0.0,
                ..GeneratedSkyParameters::default()
            }),
            dynamic: true,
        }))
    }

    fn queued_sky(world: &World) -> (f32, f32) {
        let queued = world
            .get_resource::<EnvironmentDescriptorResource>()
            .expect("descriptor resource");
        let queued = EnvironmentDescriptorLast(queued.0.clone());
        queued.dynamic_sky_time().expect("queued dynamic sky")
    }

    #[test]
    fn paused_clock_pushes_manual_values_without_advancing() {
        let mut world = World::new();
        world.insert_resource(DeltaTime(0.1));
        world.insert_resource(dynamic_sky(14.0));
        world.insert_resource(EnvironmentDescriptorResource(None));
        world.insert_resource(SkyClock {
            hours: 5.0,
            azimuth: 0.3,
            speed: 0.2,
            paused: true,
            cloud_drift: [0.0; 2],
        });

        let mut state = SkySystemState::default();
        step(&world, &mut state);

        let (hours, azimuth) = queued_sky(&world);
        assert!((hours - 5.0).abs() < 1e-5);
        assert!((azimuth - 0.3).abs() < 1e-5);
        let clock = world.get_resource::<SkyClock>().expect("sky clock");
        assert_eq!(
            clock.cloud_drift, [0.0; 2],
            "paused clock must freeze the deck"
        );
    }

    #[test]
    fn changing_wind_speed_does_not_jump_the_cloud_drift() {
        let mut world = World::new();
        world.insert_resource(DeltaTime(1.0));
        world.insert_resource(dynamic_sky_with_wind(14.0, 8.0));
        world.insert_resource(CloudSettings {
            layer: CloudLayerParameters {
                wind_speed: 8.0,
                wind_direction: 0.0,
                scale: 0.0006,
                ..CloudLayerParameters::scattered()
            },
            ..CloudSettings::default()
        });
        world.insert_resource(EnvironmentDescriptorResource(None));
        world.insert_resource(SkyClock {
            hours: 14.0,
            speed: 0.0,
            ..SkyClock::default()
        });

        let mut state = SkySystemState::default();
        step(&world, &mut state);
        let first = world
            .get_resource::<SkyClock>()
            .expect("sky clock")
            .cloud_drift[0];
        assert!((first - 0.0048).abs() < 1.0e-6, "{first}");

        world.insert_resource(CloudSettings {
            layer: CloudLayerParameters {
                wind_speed: 60.0,
                wind_direction: 0.0,
                scale: 0.0006,
                ..CloudLayerParameters::scattered()
            },
            ..CloudSettings::default()
        });
        let mut state = SkySystemState::default();
        step(&world, &mut state);
        let second = world
            .get_resource::<SkyClock>()
            .expect("sky clock")
            .cloud_drift[0];

        // The second step adds 60 m/s worth of drift; it must not re-scale the
        // already accumulated offset.
        assert!((second - 0.0408).abs() < 1.0e-6, "{second}");
    }

    #[test]
    fn unpaused_clock_advances_before_pushing() {
        let mut world = World::new();
        world.insert_resource(DeltaTime(1.0));
        world.insert_resource(dynamic_sky(14.0));
        world.insert_resource(CloudSettings::default());
        world.insert_resource(EnvironmentDescriptorResource(None));
        world.insert_resource(SkyClock {
            hours: 14.0,
            speed: 0.2,
            ..SkyClock::default()
        });

        let mut state = SkySystemState::default();
        step(&world, &mut state);

        let (hours, _) = queued_sky(&world);
        assert!((hours - 14.2).abs() < 1e-5, "{hours}");
        let clock = world.get_resource::<SkyClock>().expect("sky clock");
        assert!(
            clock.cloud_drift[0].abs() + clock.cloud_drift[1].abs() > 0.0,
            "cloud drift advanced to {:?}",
            clock.cloud_drift
        );
    }

    #[test]
    fn unchanged_paused_sky_is_not_requeued() {
        let mut world = World::new();
        world.insert_resource(DeltaTime(UPDATE_INTERVAL as f64));
        world.insert_resource(dynamic_sky(14.0));
        world.insert_resource(EnvironmentDescriptorResource(None));
        world.insert_resource(SkyClock {
            hours: 5.0,
            azimuth: 0.3,
            paused: true,
            ..SkyClock::default()
        });

        let mut state = SkySystemState::default();
        step(&world, &mut state);
        assert!(
            world
                .get_resource::<EnvironmentDescriptorResource>()
                .unwrap()
                .0
                .is_some()
        );

        world
            .get_resource_mut::<EnvironmentDescriptorResource>()
            .unwrap()
            .0 = None;
        step(&world, &mut state);
        assert!(
            world
                .get_resource::<EnvironmentDescriptorResource>()
                .unwrap()
                .0
                .is_none(),
            "an unchanged paused sky must not queue another update"
        );
    }

    #[test]
    fn a_scene_without_a_clock_is_left_alone() {
        let mut world = World::new();
        world.insert_resource(DeltaTime(1.0));
        world.insert_resource(dynamic_sky(14.0));
        world.insert_resource(EnvironmentDescriptorResource(None));

        let mut state = SkySystemState::default();
        step(&world, &mut state);

        let queued = world
            .get_resource::<EnvironmentDescriptorResource>()
            .unwrap();
        assert!(queued.0.is_none());
    }
}
