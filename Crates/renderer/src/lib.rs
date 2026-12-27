//! 3D scene rendering, post-processing, debug views, and standalone 2D/text/UI
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/rendering/>
//!
//! pipelines.
//!
//! ## Main frame graph
//!
//! [`Renderer`] schedules each frame from a [`RenderScene`] snapshot through the
//! render graph in this order:
//!
//! 1. `Compute` — optional registered compute callbacks.
//! 2. `Shadow` — directional, spot, and point shadow maps.
//! 3. `PrepareWorld` — light count and shared world bind group.
//! 4. `PlanarReflection` — optional mirrored camera passes for reflector planes.
//! 5. `Sky` — skybox/environment background.
//! 6. `Gbuffer` — deferred opaque material targets.
//! 7. `LightCulling` — tiled light grid for deferred shading.
//! 8. `DeferredLighting` — fullscreen deferred PBR lighting.
//! 9. `ClearDepth` — forward depth reset when deferred is disabled.
//! 10. `Models` / `Transparent` — forward opaque and sorted transparent draws.
//! 11. `Particles` — instanced 3D particle batches with canonical per-particle
//!     quads, material blending, and optional lit shading.
//! 12. `ReflectionProbe` — optional camera-centered scene cube map and mip
//!     chain used for reflection rays that leave the screen.
//! 13. `Glare` — optional positional-light glare, rendered before reflections
//!     so reflection rays can sample the glow.
//! 14. `Reflections` / `ReflectionComposite` — optional screen-space
//!     reflections, traced after transparency so reflected rays sample both
//!     opaque and blended geometry.
//! 15. `Clouds` / `CloudComposite` — optional raymarched volumetric clouds and
//!     scene-cloud-shadow composite.
//! 16. `Bloom` — HDR bloom chain.
//! 17. `VolumetricInject` — froxel volumetric scattering (composited in tonemap).
//! 18. `Tonemap` — exposure, bloom/glare, volumetric composite, gamma/contrast.
//! 19. Anti-aliasing — for `Taa`, a `TaaMotion` per-object motion-vector pass
//!     followed by the `Taa` HDR resolve via the jittered camera; otherwise
//!     `Fxaa` / `Smaa` on the LDR output.
//! 20. `DebugOverview` / `DebugView` — pipeline stage atlas and fullscreen
//!     debug stage, recorded last when enabled via [`DebugView`] and
//!     [`DebugChannels`].
//!
//! Passes declare resource reads/writes to [`ignit_render_graph::RenderGraph`],
//! which compiles the dependency order and records per-pass CPU timings. When
//! the scene viewport is inset or hidden, the renderer composites the scene
//! into the reserved rectangle (or clears it to the viewport background) and
//! still records overlays.
//!
//! ## Render layers and overlays
//!
//! Overlay work is passed to [`Renderer::render`] through an
//! [`OverlayCallback`]: the callback records into the scene command encoder and
//! may return extra command buffers that are submitted together with the scene.
//! The runtime's `RenderLayer` overlay system uses
//! this boundary for the main-encoder layers (including 3D debug overlays),
//! the `RenderLayer::UI` main-submit layer, and owned submissions recorded after
//! the scene. [`Renderer::render_to`] can render the scene into an offscreen
//! target while clearing a separate output target for overlays, and
//! [`Renderer::render_with_compute`] records compute work before the shadow
//! pass.
//!
//! ## 2D, text, and UI paths
//!
//! Separate from the 3D graph, the crate exposes standalone overlay renderers
//! that draw alpha-blended geometry with no depth testing after the scene:
//!
//! - [`Renderer2D`] with [`Camera2DUniform`] draws solid-color 2D shapes from
//!   [`ignit_2d::Vertex2D`] vertices through [`Renderer::render_2d`].
//! - [`TextRenderer`] with [`SdfParamsUniform`] samples an SDF glyph atlas
//!   uploaded from [`ignit_text::SdfAtlas`] through [`Renderer::render_text`].
//! - [`UiRenderer`] draws SDF rounded-rectangle UI primitives through
//!   [`Renderer::render_ui`]. The retained ECS UI stack uses the same vertex
//!   format through `ignit_ui_render`.
//!
//! Configuration is controlled through [`AntiAliasing`], [`SmaaQuality`],
//! deferred/reflection toggles, exposure/bloom/glare/contrast settings, scene
//! viewport setters, and the debug inspection toggles such as [`DebugView`].
//!
//! ```
//! use ignit_renderer::{DebugChannel, DebugChannels, DebugView, SmaaQuality};
//!
//! assert_eq!(DebugView::Off.label(), "Off");
//! assert!(DebugChannels::default().contains(DebugChannel::Red));
//! let _ = SmaaQuality::default();
//! ```

mod clouds;
mod debug_view;
mod deferred;
mod fxaa;
mod light_culling;
mod motion;
mod particles;
mod reflection;
mod reflection_probe;
mod renderer;
mod renderer_2d;
mod renderer_text;
mod renderer_ui;
mod scene;
mod smaa;
mod taa;
mod timestamp_readback;
mod timestamp_writes;
mod tonemap;
mod volumetric;

pub use debug_view::{DebugChannel, DebugChannels, DebugView};
pub use particles::{
    Particle2DRenderer, ParticleBatch, ParticleBlendMode, ParticleInstance, ParticleMaterial,
    ParticleRenderList, ParticleRenderTarget,
};
pub use renderer::*;
pub use renderer_2d::{Camera2DUniform, Renderer2D};
pub use renderer_text::{SdfParamsUniform, TextRenderer};
pub use renderer_ui::UiRenderer;
pub use scene::{GlareLight, MAX_GLARE_LIGHTS, RenderCamera, RenderScene, VolumetricClouds};
pub use smaa::SmaaQuality;
