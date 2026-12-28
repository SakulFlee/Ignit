//! Standalone Ignit project launcher.
//!
//! Launches the RON-authored launcher screen for managing, adding, creating,
//! and opening projects. Opening a project starts its app with the editor
//! overlay visible; `IGNIT_EDITOR_OPEN=Assets/...` opens a document directly
//! in the unified editor instead.

use std::sync::{Arc, Mutex};

use ignit::app::{App, AppSettings};
use ignit::editor_app::{
    EDITOR_OPEN_ENV, EditorAppModule, EditorAppSettings, EditorLauncherModule,
    EditorLauncherSettings,
};
use ignit::logging::{error, info};
use ignit::ui_render::UiRenderModule;
use ignit::ui_text::TextEngine;

const NAME: &str = "Ignit Launcher";

/// Starts the standalone Ignit project launcher.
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
    let app_settings = AppSettings {
        fullscreen: false,
        name: NAME.to_string(),
        back_presses_to_exit: 3,
        ..AppSettings::default()
    };
    let opened_document = std::env::var(EDITOR_OPEN_ENV)
        .ok()
        .filter(|path| !path.trim().is_empty());
    let result = if let Some(path) = opened_document {
        let settings = EditorAppSettings {
            title: NAME.to_string(),
            initial_document: Some(path),
            toggle_key: Some(ignit::winit::keyboard::KeyCode::F1),
            start_visible: true,
            manage_debug_ui: true,
            ..Default::default()
        };
        App::new()
            .add_module(UiRenderModule::new(text))
            .add_module(ignit::debug_ui::DebugUiModule::new().without_toggle())
            .add_module(EditorAppModule::new(settings))
            .add_module(ignit::audio::AudioModule::new())
            .liftoff(event_loop, app_settings)
    } else {
        App::new()
            .add_module(UiRenderModule::new(text))
            .add_module(EditorLauncherModule::new(EditorLauncherSettings::default()))
            .liftoff(event_loop, app_settings)
    };
    match result {
        Ok(()) => info!("Ignit launcher exited cleanly"),
        Err(error) => error!("Ignit launcher runtime failure: {error:?}"),
    }
}
