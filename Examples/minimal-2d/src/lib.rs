//! A minimal 2D scene with shapes and no assets.

use ignit::app::{App, AppSettings, Module, Scene2DModule};
use ignit::cgmath::Vector2;
use ignit::ecs::{System, World};
use ignit::ecs_bridge::{
    ActiveCamera2D, Camera2DComponent, EnvironmentDescriptorResource, Shape2D, Transform2D,
};
use ignit::logging::{self, error, info};
use ignit::resources::WorldEnvironmentDescriptor;
use ignit::twod::Camera2D;

/// Cargo package name used as the window title.
pub const NAME: &str = env!("CARGO_PKG_NAME");

/// Starts the minimal 2D example on the current platform.
#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    #[cfg(not(target_os = "android"))]
    logging::init();

    let event_loop = event_loop_result.expect("Event Loop failure");

    // The debug overlay renders through the same text engine as the UI layer.
    let ui_text = std::sync::Arc::new(std::sync::Mutex::new(ignit::ui_text::TextEngine::new()));

    let app_settings = AppSettings {
        fullscreen: std::env::var("IGNIT_FULLSCREEN").map_or(true, |value| value != "0"),
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        .add_module(ignit::ui_render::UiRenderModule::new(ui_text))
        .add_module(Scene2DModule::new())
        .add_module(GameModule)
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        .add_module(ignit::editor_app::EditorAppModule::new(
            ignit::editor_app::EditorAppSettings {
                title: NAME.to_string(),
                initial_document: None,
                toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
                start_visible: false,
                manage_debug_ui: true,
                ..Default::default()
            },
        ))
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
        // A 2D-only scene has no use for the 3D skybox or its IBL textures.
        ecs.insert_resource(EnvironmentDescriptorResource(Some(
            WorldEnvironmentDescriptor::None,
        )));

        // World-2D uses meters. A zoom of 100 therefore maps one world unit
        // to 100 screen pixels.
        let camera = ecs.spawn_entity();
        ecs.attach_component(&camera, Camera2DComponent(Camera2D::orthographic(100.0)))
            .unwrap();
        ecs.insert_resource(ActiveCamera2D(camera));

        let shapes = [
            (
                Transform2D::from_translation(Vector2::new(-2.5, 1.0)),
                Shape2D::quad(Vector2::new(1.0, 1.0), [0.9, 0.3, 0.2, 1.0]).with_z(0.0),
            ),
            (
                Transform2D::from_translation(Vector2::new(0.0, 0.0)),
                Shape2D::circle(0.5, [0.2, 0.8, 0.3, 1.0]).with_z(1.0),
            ),
            (
                Transform2D {
                    rotation: 0.25,
                    ..Transform2D::from_translation(Vector2::new(2.5, 1.0))
                },
                Shape2D::triangle(Vector2::new(1.0, 1.0), [0.3, 0.4, 0.9, 1.0]).with_z(2.0),
            ),
            (
                Transform2D::from_translation(Vector2::new(-1.5, -2.0)),
                Shape2D::quad(Vector2::new(1.5, 0.8), [1.0, 1.0, 0.2, 1.0]).with_z(3.0),
            ),
            (
                Transform2D::from_translation(Vector2::new(1.5, -2.0)),
                Shape2D::polygon(6, Vector2::new(1.0, 1.0), [0.2, 0.8, 0.8, 1.0]).with_z(4.0),
            ),
        ];

        for (transform, shape) in shapes {
            ecs.spawn_bundle((transform, shape));
        }

        info!("Created 2D scene with 5 shapes");
        vec![]
    }
}
