//! Ignit UI renderer: batched quads, glyphs, textures, and scissor clipping.
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/ui/architecture.html>
//!
//!
//! This crate turns an [`ignit_ui::UiDrawList`] produced by the retained UI
//! phase into a single batched wgpu overlay pass. It contains three pieces:
//!
//! * [`UiRenderer`] converts draw commands into [`UiVertex`] quads, merges
//!   consecutive quads that share a shader mode, texture, and clip rectangle
//!   into [`UiBatch`]es, and records them into a render pass with per-batch
//!   scissor rectangles.
//! * [`UiLayerRenderer`] adapts [`UiRenderer`] to the engine's
//!   [`ignit_app::LayerRenderer`] hook at `RenderLayer::UI`, using
//!   `OverlaySubmission::MainSubmit` so the UI is recorded after the
//!   main-encoder scene and debug layers.
//! * [`UiRenderModule`] registers the UI resources, the [`UiLayerRenderer`],
//!   and the pre-game UI update system that feeds the renderer.
//!
//! # Batching and clipping
//!
//! Every draw command becomes two triangles (six vertices). The vertex shader
//! converts screen-space physical pixel positions to NDC and the fragment
//! shader implements five shape modes from [`UiVertex::params`]: rounded
//! rectangles, glyph atlas coverage, textured images, rounded borders, and
//! blurred shadows. A batch is split whenever the shape mode, texture binding,
//! or clip rectangle changes. During rendering each batch intersects its clip
//! with the target bounds, applies that rectangle with `set_scissor_rect`, and
//! binds the batch texture before issuing its draw.
//!
//! # Textures and glyph atlases
//!
//! Shapes use a 1x1 white texture, and images registered with
//! [`UiRenderer::register_texture`] are bound with a linear sampler under a
//! caller-visible name that resolves to an id. Text is shaped by
//! [`ignit_ui_text::TextEngine`] into an R8 glyph coverage atlas whose page
//! size is shared with the renderer. [`UiRenderer::upload_atlas`] uploads only
//! dirty pages into lazily created `R8Unorm` page textures sampled with nearest
//! filtering; each glyph quad carries its page index in
//! [`UiTextureRef::Atlas`]. The layer renderer also keeps the reserved scene
//! viewport texture and render-stage debug atlas texture registered, using
//! revision counters from the ECS resources to refresh their bind groups when
//! the runtime publishes new views.
//!
//! # UI phase and runtime integration
//!
//! [`UiRenderModule`] implements [`ignit_app::Module`]. Its `setup` installs
//! the retained UI resources, the clipboard resource, and [`UiTextResource`],
//! its `register_overlays` pushes a [`UiLayerRenderer`], and its `ui_systems`
//! registers the `ignit-ui-update` system. That system runs in the engine's
//! `UiSchedule`, which executes after the core schedule and before the game
//! schedule. The UI phase therefore runs with `&mut World` after timing
//! resources are refreshed and before gameplay systems, so games observe the
//! same frame's input capture and UI events.
//!
//! The update system drains queued window events into [`ignit_ui::UiInputState`],
//! updates the quick menu and text scaling, runs [`ignit_ui::update`], and
//! publishes text statistics and input capture. It also forwards docking state:
//! the logical [`ignit_ui::UiViewportRect`] and [`ignit_ui::UiDockState`] are
//! converted with the window scale factor into a physical [`SceneViewport`]
//! (or a hidden viewport when the dock viewport is closed), and a floating dock
//! viewport switches `ScenePresentationMode` to the offscreen texture path.
//! `UiLayerRenderer` then registers that offscreen scene target so the UI can
//! sample it as the reserved scene-viewport image.
//!
//! # Example
//!
//! ```no_run
//! use std::sync::{Arc, Mutex};
//! use ignit_ui_render::UiRenderModule;
//! use ignit_ui_text::TextEngine;
//!
//! let text = Arc::new(Mutex::new(TextEngine::new()));
//! let module = UiRenderModule::new(text);
//! // App::new().add_module(module) ...
//! ```
//!
//! [`SceneViewport`]: ignit_ecs_bridge::SceneViewport

mod quick_menu;
mod renderer;
mod runtime;

pub use renderer::{UiBatch, UiLayerRenderer, UiRenderStats, UiRenderer, UiTextureRef, UiVertex};
pub use runtime::{UiRenderModule, UiTextResource};
