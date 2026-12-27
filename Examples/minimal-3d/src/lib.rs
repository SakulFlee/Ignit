//! Minimal procedural 3D example.
//!
//! Builds a small scene from procedural geometry with a camera, spotlight, and
//! the unified editor and debug overlays. Run with `cargo run -p
//! template_minimal_3d` from the repository root or `cargo run` from this
//! directory.
use std::sync::{Arc, Mutex};

use ignit::app::{App, AppSettings, Module, sys_camera_controller, sys_ortho_dolly};
use ignit::cgmath::{InnerSpace, Point3, Rad, Vector3};
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera, CameraDescriptor, CursorGrabConfig, EnvironmentDescriptorResource,
    LightDescriptor, LightDirty, ModelDescriptor, ModelDirty, ModelInstances, Position, Rotation,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use ignit::logging;
use ignit::logging::{error, info};
use ignit::particles::{
    ColorGradient, FloatRange, ParticleBlendMode, ParticleEffect, ParticleEmission,
    ParticleEmitter, ParticleMaterial, ParticleModule,
};
use ignit::procgeo::scene::{
    EntityDescriptor, SceneBuilder, SceneMaterial, SceneShape, TransformDef,
};
use ignit::resources::{
    GeneratedSkyParameters, SamplingType, ShadowCaster, WorldEnvironmentDescriptor,
};

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

/// Starts the minimal 3D example on the current platform.
#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    logging::init();

    let event_loop = event_loop_result.expect("Event Loop failure");

    // The debug overlay renders through the same text engine as the UI layer.
    let ui_text = Arc::new(Mutex::new(ignit::ui_text::TextEngine::new()));

    let app_settings = AppSettings {
        fullscreen: std::env::var("IGNIT_FULLSCREEN").map_or(true, |value| value != "0"),
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        .add_module(ignit::ui_render::UiRenderModule::new(ui_text))
        .add_module(GameModule)
        .add_module(ParticleModule)
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        .add_module(ignit::editor_app::EditorAppModule::new(
            ignit::editor_app::EditorAppSettings {
                title: NAME.to_string(),
                scene_path: None,
                ui_path: None,
                toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
                start_visible: false,
                manage_debug_ui: true,
                ..Default::default()
            },
        ))
        .add_module(ignit::touch_ui::TouchUiModule)
        .add_module(ignit::audio::AudioModule::new())
        .liftoff(event_loop, app_settings)
    {
        Ok(()) => info!("Cleanly exited!"),
        Err(e) => error!("Runtime failure: {e:?}"),
    }
}

struct GameModule;

impl Module for GameModule {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &ignit::wgpu::Device,
        _queue: &ignit::wgpu::Queue,
    ) -> Vec<Box<dyn System>> {
        // Spawn camera looking at the scene
        let camera = ecs.spawn_entity();
        ecs.attach_component(
            &camera,
            CameraDescriptor {
                label: "Default".into(),
                aspect: 16.0 / 9.0,
                fovy: Rad(std::f32::consts::FRAC_PI_4),
                projection_mode: Default::default(),
                ortho_height: 10.0,
                near: 0.1,
                far: 10000.0,
                global_gamma: 2.2,
            },
        )
        .unwrap();
        ecs.attach_component(&camera, Position(Point3::new(0.0, 3.0, 5.0)))
            .unwrap();
        let mut rot = Rotation::identity();
        rot.rotate_yaw(Rad(std::f32::consts::FRAC_PI_2));
        rot.rotate_pitch(Rad(-0.3));
        ecs.attach_component(&camera, rot).unwrap();
        ecs.insert_resource(ActiveCamera(camera));
        ecs.insert_resource(CursorGrabConfig(true));

        // Dynamic procedural sky for ambient lighting
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::Generated {
                cube_face_size: 256,
                sampling_type: SamplingType::GaussianBlur,
                custom_specular_mip_level_count: Some(3),
                parameters: Some(GeneratedSkyParameters::default()),
                dynamic: true,
            },
        )));

        // Build a minimal scene: a cube sitting on a plane
        let mut scene = SceneBuilder::new();
        scene.add_material(
            "floor",
            SceneMaterial::Color {
                albedo: [0.2, 0.2, 0.25, 1.0],
                metallic: 0.0,
                roughness: 0.95,
            },
        );
        scene.add_material(
            "cube",
            SceneMaterial::Color {
                albedo: [0.9, 0.3, 0.2, 1.0],
                metallic: 0.0,
                roughness: 0.5,
            },
        );
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: None,
            label: Some("Floor".into()),
            shape: SceneShape::Plane {
                size: [10.0, 10.0],
                subdivisions: 2,
            },
            material: "floor".into(),
            transform: TransformDef::default(),
            material_override: None,
        });
        scene.add_entity(EntityDescriptor {
            physics: None,
            id: None,
            label: Some("Cube".into()),
            shape: SceneShape::Box {
                size: [1.0, 1.0, 1.0],
            },
            material: "cube".into(),
            transform: TransformDef {
                position: [0.0, 0.5, 0.0],
                ..Default::default()
            },
            material_override: None,
        });

        // Spawn the generated meshes as renderable entities
        for (mesh, material, transform) in scene.build() {
            let entity = ecs.spawn_entity();
            ecs.attach_component(
                &entity,
                ModelDescriptor {
                    label: "procgeo".into(),
                    mesh: Arc::new(mesh),
                    materials: vec![material],
                },
            )
            .unwrap();

            let mut instances = ModelInstances::new();
            instances.add_instance(transform);
            ecs.attach_component(&entity, instances).unwrap();
            ecs.attach_component(&entity, ModelDirty(true)).unwrap();
        }

        // Spotlight aimed at the cube
        let spot_pos = Point3::new(3.0, 5.0, 3.0);
        let cube_target = Point3::new(0.0, 0.5, 0.0);
        let dir = (cube_target - spot_pos).normalize();
        let spot_light = ecs.spawn_entity();
        ecs.attach_component(
            &spot_light,
            LightDescriptor::new_spot(
                Vector3::new(1.0, 1.0, 1.0),
                30.0,
                Vector3::new(dir.x, dir.y, dir.z),
                0.1,
                0.44,
            ),
        )
        .unwrap();
        ecs.attach_component(&spot_light, Position(spot_pos))
            .unwrap();
        ecs.attach_component(&spot_light, LightDirty(true)).unwrap();
        ecs.attach_component(
            &spot_light,
            ShadowCaster {
                cascade_count: 0,
                bias: 0.0002,
                ..Default::default()
            },
        )
        .unwrap();

        // A small additive ember column above the cube showcases the particle
        // simulation and billboard render path without any external assets.
        let ember_effect = ParticleEffect {
            label: "Ember Column".into(),
            capacity: 512,
            material: ParticleMaterial {
                blend_mode: ParticleBlendMode::Additive,
                tint: [1.0, 0.65, 0.25, 0.7],
                ..Default::default()
            },
            emission: ParticleEmission {
                rate: 42.0,
                ..Default::default()
            },
            lifetime: FloatRange::new(0.8, 1.6),
            speed: FloatRange::new(0.25, 0.8),
            size: FloatRange::new(0.035, 0.09),
            velocity_direction: Vector3::new(0.0, 1.0, 0.0),
            velocity_spread: 0.65,
            color_over_lifetime: ColorGradient::linear(
                [1.0, 0.65, 0.25, 1.0],
                [1.0, 0.15, 0.05, 0.0],
            ),
            acceleration: Vector3::new(0.0, 0.2, 0.0),
            drag: 0.15,
            seed: 0xE3BE_1234,
            ..Default::default()
        };
        ecs.spawn_bundle((
            Position(Point3::new(0.0, 1.1, 0.0)),
            Rotation::identity(),
            ParticleEmitter::new(Arc::new(ember_effect)),
        ));

        vec![sys_camera_controller(), sys_ortho_dolly()]
    }
}
