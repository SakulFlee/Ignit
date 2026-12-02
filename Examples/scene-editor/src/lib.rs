use std::sync::{Arc, Mutex};

use ignit::app::{App, AppSettings};
use ignit::logging::{error, info};
use ignit::scene_editor::{SceneEditorModule, SceneEditorSettings};
use ignit::ui_render::UiRenderModule;
use ignit::ui_text::TextEngine;

pub const NAME: &str = "Ignit Scene Editor";

#[ignit::main]
pub fn entrypoint(
    event_loop_result: Result<
        ignit::winit::event_loop::EventLoop<()>,
        ignit::winit::error::EventLoopError,
    >,
) {
    ignit::logging::init();
    let event_loop = event_loop_result.expect("Event loop failure");
    let text = Arc::new(Mutex::new(TextEngine::new()));
    let settings = SceneEditorSettings {
        title: NAME.to_string(),
        document_path: Some("Assets/Scenes/scene_demo.ron".to_string()),
        ..Default::default()
    };
    let app_settings = AppSettings {
        fullscreen: false,
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };

    match App::new()
        .add_module(UiRenderModule::new(text))
        .add_module(SceneEditorModule::new(settings))
        .liftoff(event_loop, app_settings)
    {
        Ok(()) => info!("Cleanly exited!"),
        Err(error) => error!("Runtime failure: {error:?}"),
    }
}
