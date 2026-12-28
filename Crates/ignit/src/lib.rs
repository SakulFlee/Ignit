//! # Ignit Engine
//!
//! Ignit is a cross-platform real-time 3D rendering engine and framework written
//! in Rust. It renders PBR scenes with [wgpu] and WGSL and provides an ECS, a
//! retained UI stack, opt-in Rapier physics, spatial audio, a glTF importer,
//! and an editor.
//!
//! This crate is the facade: it re-exports the engine crates under stable names
//! (`app`, `ecs`, `renderer`, `ui`, `physics_2d`, …) and exposes the entry
//! point. The user guide, including the core concepts and deep dives, lives at
//! <https://ignit-gfx.gitlab.io/Ignit/>. The runnable templates live in
//! `Examples/` in the repository. This API reference is the detailed reference
//! for the re-exported items.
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
//! ignit = "1.9"
//! ```
//!
//! Physics is opt-in: enable `physics2d`, `physics3d`, or both. Audio is
//! enabled by default through the `audio` feature. See
//! [Feature flags](feature_flags).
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
//! ## User guide
//!
//! The user guide covers concepts, workflows, feature guides, and deep dives:
//! <https://ignit-gfx.gitlab.io/Ignit/>.
//!
//! - [Installation](https://ignit-gfx.gitlab.io/Ignit/getting-started/installation.html)
//!   and [Your first app](https://ignit-gfx.gitlab.io/Ignit/getting-started/first-app.html)
//! - [The ECS is the engine](https://ignit-gfx.gitlab.io/Ignit/concepts/ecs.html)
//!   and [Descriptors and realization](https://ignit-gfx.gitlab.io/Ignit/concepts/descriptors.html)
//! - [Core, modules, and replaceable backends](https://ignit-gfx.gitlab.io/Ignit/concepts/architecture.html)
//! - [Rendering](https://ignit-gfx.gitlab.io/Ignit/rendering/),
//!   [physics](https://ignit-gfx.gitlab.io/Ignit/physics/),
//!   [audio](https://ignit-gfx.gitlab.io/Ignit/audio/),
//!   [UI](https://ignit-gfx.gitlab.io/Ignit/ui/), and
//!   [editor](https://ignit-gfx.gitlab.io/Ignit/editor/) guides
//! - [Writing a module](https://ignit-gfx.gitlab.io/Ignit/extending/writing-a-module.html)
//!   and [Replacing a subsystem backend](https://ignit-gfx.gitlab.io/Ignit/extending/replacing-a-backend.html)
//! - [Feature flags](https://ignit-gfx.gitlab.io/Ignit/reference/feature-flags.html),
//!   [CLI](https://ignit-gfx.gitlab.io/Ignit/reference/cli.html), and
//!   [CI and environments](https://ignit-gfx.gitlab.io/Ignit/ci/)
//!
//! ## Crate map
//!
//! The most-used re-exports are [`app`], [`ecs`], [`ecs_bridge`], [`renderer`],
//! [`resources`], [`twod`], [`ui`], [`ui_render`], [`text`], [`procgeo`],
//! [`scene_document`], [`importer`], [`physics`], and the [`wgpu`], [`winit`],
//! and [`cgmath`] re-exports used by application code. Feature-gated backends appear as
//! `physics_2d` and `physics_3d`; [`audio`] is always present and exposes the
//! mixer through the `audio` feature.
//!
//! [wgpu]: https://wgpu.rs

#![cfg_attr(docsrs, feature(doc_cfg))]

/// Cargo feature flags, defaults, and docs.rs behavior.
///
/// The feature definitions live in this crate's `Cargo.toml`; this module
/// collects the reference table for docs.rs readers.
#[doc = include_str!("../docs/feature-flags.md")]
pub mod feature_flags {}

/// 2D camera, shapes, batching, and vertices.
///
/// See the [2D guide](https://ignit-gfx.gitlab.io/Ignit/2d/).
pub use ignit_2d as twod;
pub use ignit_animation as animation;
/// Application runtime, modules, schedules, render settings, and realization.
///
/// See [Schedules and the frame](https://ignit-gfx.gitlab.io/Ignit/concepts/schedules.html).
pub use ignit_app as app;
pub use ignit_app::{TouchControlsConfig, set_touch_controls, touch_controls};
/// Audio foundation types plus the optional Kira/cpal backend.
///
/// See the [Audio guide](https://ignit-gfx.gitlab.io/Ignit/audio/).
pub use ignit_audio as audio;
pub use ignit_billboard as billboard;
pub use ignit_camera as camera;
pub use ignit_debug_render as debug_render;
pub use ignit_debug_ui as debug_ui;
/// Entity-component-system world, queries, events, and schedules.
///
/// See [The ECS is the engine](https://ignit-gfx.gitlab.io/Ignit/concepts/ecs.html).
pub use ignit_ecs as ecs;
/// Engine-specific ECS components and resources, including descriptors.
///
/// See [Descriptors and realization](https://ignit-gfx.gitlab.io/Ignit/concepts/descriptors.html).
pub use ignit_ecs_bridge as ecs_bridge;
/// Headless editor shell for documents, selection, panels, and snapshot undo/redo.
///
/// See the [Editor guide](https://ignit-gfx.gitlab.io/Ignit/editor/).
pub use ignit_editor as editor;
pub use ignit_editor_app as editor_app;
/// Cross-platform asset, storage, and cache I/O.
///
/// See [Assets and the content pipeline](https://ignit-gfx.gitlab.io/Ignit/concepts/assets.html).
pub use ignit_file_manager as file_manager;
/// Asynchronous glTF 2.0 importer, skins, clips, and optional colliders.
///
/// See [Assets and the content pipeline](https://ignit-gfx.gitlab.io/Ignit/concepts/assets.html).
pub use ignit_importer_gltf as importer;
/// CPU-simulated, GPU-ready particle emitters and 3D/2D rendering.
pub use ignit_particles as particles;
/// Backend-agnostic physics types shared by the 2D and 3D backends.
///
/// See [Physics](https://ignit-gfx.gitlab.io/Ignit/physics/) and
/// [Core, modules, and replaceable backends](https://ignit-gfx.gitlab.io/Ignit/concepts/architecture.html).
pub use ignit_physics as physics;
/// Rapier 2D backend behind the `physics2d` feature.
///
/// See [2D physics](https://ignit-gfx.gitlab.io/Ignit/physics/2d.html).
#[cfg(feature = "physics2d")]
#[cfg_attr(docsrs, doc(cfg(feature = "physics2d")))]
pub use ignit_physics_2d as physics_2d;
/// Rapier 3D backend behind the `physics3d` feature.
///
/// See [3D physics](https://ignit-gfx.gitlab.io/Ignit/physics/3d.html).
#[cfg(feature = "physics3d")]
#[cfg_attr(docsrs, doc(cfg(feature = "physics3d")))]
pub use ignit_physics_3d as physics_3d;
/// Procedural shapes and serialized scenes, with optional physics declarations.
///
/// See [Your first app](https://ignit-gfx.gitlab.io/Ignit/getting-started/first-app.html).
pub use ignit_procgeo as procgeo;
/// 3D scene rendering, post-processing, debug views, and 2D/text/UI pipelines.
///
/// See the [Rendering guide](https://ignit-gfx.gitlab.io/Ignit/rendering/).
pub use ignit_renderer as renderer;
pub use ignit_resources as resources;
/// Unified versioned scene documents for 3D, 2D, and UI scenes, with layer
/// resolution and the 2D scene editor document.
pub use ignit_scene_document as scene_document;
pub use ignit_scene_editor as scene_editor;
pub use ignit_serialization as serialization;
pub use ignit_shader_compute as shader_compute;
pub use ignit_shader_preprocessor as shader_preprocessor;
pub use ignit_text as text;
pub use ignit_touch_ui as touch_ui;
/// ECS-native retained UI core: nodes, layout, themes, documents, widgets, docking.
///
/// See the [UI guide](https://ignit-gfx.gitlab.io/Ignit/ui/).
pub use ignit_ui as ui;
pub use ignit_ui_editor as ui_editor;
/// Batched UI overlay renderer and UI update phase.
///
/// See the [UI guide](https://ignit-gfx.gitlab.io/Ignit/ui/).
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
