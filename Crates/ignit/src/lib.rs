//! # Ignit Engine
//!
//! Ignit is a cross-platform real-time 3D rendering engine and framework written
//! in Rust. It renders PBR scenes with [wgpu] and WGSL and provides an ECS, a
//! retained UI stack, opt-in Rapier physics, a glTF importer, and an editor.
//!
//! This crate is the facade: it re-exports the engine crates under stable names
//! (`app`, `ecs`, `renderer`, `ui`, `physics_2d`, …) and exposes the entry
//! point. The [guide] documents how the pieces fit together; the runnable
//! templates live in `Examples/` in the repository.
//!
//! ## Install
//!
//! ```shell
//! cargo install ignit-cli
//! ignit init my-game --template all-in-one
//! cd my-game
//! ignit run
//! ```
//!
//! Or depend on the engine directly:
//!
//! ```toml
//! [dependencies]
//! ignit = "1.7"
//! ```
//!
//! Physics is opt-in: enable `physics2d`, `physics3d`, or both. Audio is
//! enabled by default through the `audio` feature. See
//! [Feature flags](guide::feature_flags).
//!
//! ## Quick start
//!
//! An application is an [`App`](app::App) plus one or more
//! [`Module`](app::Module)s. A module's `setup` receives the ECS world and the
//! `wgpu` device/queue once, then returns the systems that run every frame. The
//! `#[ignit::main]` attribute generates the desktop, Android, and iOS entry
//! points; applications normally use it instead of building the event loop by
//! hand.
//!
//! ```no_run
//! use ignit::app::{App, AppSettings, Module};
//! use ignit::ecs::{System, World};
//!
//! struct Game;
//!
//! impl Module for Game {
//!     fn setup(
//!         &self,
//!         _world: &mut World,
//!         _device: &ignit::wgpu::Device,
//!         _queue: &ignit::wgpu::Queue,
//!     ) -> Vec<Box<dyn System>> {
//!         Vec::new()
//!     }
//! }
//!
//! # fn main() -> Result<(), ignit::winit::error::EventLoopError> {
//! let event_loop = ignit::winit::event_loop::EventLoop::builder().build()?;
//! App::new()
//!     .add_module(Game)
//!     .liftoff(event_loop, AppSettings::default())
//! # }
//! ```
//!
//! The full scene example is in [Getting started](guide::getting_started).
//!
//! ## Guide
//!
//! - [Getting started](guide::getting_started)
//! - [Modules and schedules](guide::modules_and_schedules)
//! - [Rendering and assets](guide::rendering_and_assets)
//! - [Physics](guide::physics)
//! - [Audio](guide::audio)
//! - [UI](guide::ui)
//! - [Feature flags](guide::feature_flags)
//!
//! ## Crate map
//!
//! The most-used re-exports are [`app`], [`ecs`], [`ecs_bridge`], [`renderer`],
//! [`resources`], [`twod`], [`ui`], [`ui_render`], [`text`], [`procgeo`],
//! [`importer`], [`physics`], and the [`wgpu`], [`winit`], and [`cgmath`]
//! re-exports used by application code. Feature-gated backends appear as
//! `physics_2d` and `physics_3d`; [`audio`] is always present and exposes the
//! mixer through the `audio` feature.
//!
//! [wgpu]: https://wgpu.rs

#![cfg_attr(docsrs, feature(doc_cfg))]

/// Long-form engine guide.
///
/// The chapters are included from `Crates/ignit/docs/` so they ship with the
/// crate and render on docs.rs.
pub mod guide {
    /// Creating a project, the module pattern, and a complete scene.
    #[doc = include_str!("../docs/getting-started.md")]
    pub mod getting_started {}

    /// Modules, systems, commands, intervals, and frame order.
    #[doc = include_str!("../docs/modules-and-schedules.md")]
    pub mod modules_and_schedules {}

    /// Descriptors, render settings, overlays, and the asset pipeline.
    #[doc = include_str!("../docs/rendering-and-assets.md")]
    pub mod rendering_and_assets {}

    /// The opt-in 2D and 3D physics backends.
    #[doc = include_str!("../docs/physics.md")]
    pub mod physics {}

    /// Clips, mixer buses, listener tracking, and spatial emitters.
    #[doc = include_str!("../docs/audio.md")]
    pub mod audio {}

    /// The retained UI stack, documents, docking, and editors.
    #[doc = include_str!("../docs/ui.md")]
    pub mod ui {}

    /// Cargo features, defaults, and docs.rs behavior.
    #[doc = include_str!("../docs/feature-flags.md")]
    pub mod feature_flags {}
}

pub use ignit_2d as twod;
pub use ignit_animation as animation;
pub use ignit_app as app;
pub use ignit_app::{TouchControlsConfig, set_touch_controls, touch_controls};
pub use ignit_audio as audio;
pub use ignit_billboard as billboard;
pub use ignit_camera as camera;
pub use ignit_debug_render as debug_render;
pub use ignit_debug_ui as debug_ui;
pub use ignit_ecs as ecs;
pub use ignit_ecs_bridge as ecs_bridge;
pub use ignit_editor as editor;
pub use ignit_editor_app as editor_app;
pub use ignit_file_manager as file_manager;
pub use ignit_importer_gltf as importer;
pub use ignit_physics as physics;
#[cfg(feature = "physics2d")]
#[cfg_attr(docsrs, doc(cfg(feature = "physics2d")))]
pub use ignit_physics_2d as physics_2d;
#[cfg(feature = "physics3d")]
#[cfg_attr(docsrs, doc(cfg(feature = "physics3d")))]
pub use ignit_physics_3d as physics_3d;
pub use ignit_procgeo as procgeo;
pub use ignit_renderer as renderer;
pub use ignit_resources as resources;
pub use ignit_scene_editor as scene_editor;
pub use ignit_serialization as serialization;
pub use ignit_shader_compute as shader_compute;
pub use ignit_shader_preprocessor as shader_preprocessor;
pub use ignit_text as text;
pub use ignit_touch_ui as touch_ui;
pub use ignit_ui as ui;
pub use ignit_ui_editor as ui_editor;
pub use ignit_ui_render as ui_render;
pub use ignit_ui_text as ui_text;

#[cfg(test)]
/// Test-only wgpu adapter helpers used by the crate's integration tests.
pub mod wgpu_test_adapter;

pub use ignit_core::{cache, logging, mip_level, or, quaternion};

// Bootstrapping: `#[ignit::main]` on an app's entrypoint generates the
// desktop, Android, and iOS entrypoints.
pub use ignit_macros::main;

// Re-exports
pub use cgmath;
#[cfg(feature = "gamepad_gilrs")]
#[cfg_attr(docsrs, doc(cfg(feature = "gamepad_gilrs")))]
pub use gilrs;
pub use wgpu;
pub use winit;
