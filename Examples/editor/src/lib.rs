//! Unified Ignit editor demo application.
//!
//! Opens the UI and scene document editors in one shared shell with document
//! tabs and per-document undo/redo. Run with `cargo run -p ignit_editor_demo`
//! from the repository root or `cargo run` from this directory.
use std::sync::{Arc, Mutex};

use ignit::app::{App, AppSettings};
use ignit::editor_app::{EditorAppModule, EditorAppSettings};
use ignit::logging::{error, info};
use ignit::ui_render::UiRenderModule;
use ignit::ui_text::TextEngine;

/// Window title of the editor demo application.
pub const NAME: &str = "Ignit Editor";

/// Starts the unified editor demo on the current platform.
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
    let settings = EditorAppSettings {
        title: NAME.to_string(),
        scene_path: Some("Assets/Scenes/scene_demo.ron".to_string()),
        ui_path: Some("Assets/Scenes/editor_demo.ui.ron".to_string()),
        toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
        manage_debug_ui: true,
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
        .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
        .add_module(EditorAppModule::new(settings))
        .add_module(ignit::audio::AudioModule::new())
        .liftoff(event_loop, app_settings)
    {
        Ok(()) => info!("Cleanly exited!"),
        Err(error) => error!("Runtime failure: {error:?}"),
    }
}
