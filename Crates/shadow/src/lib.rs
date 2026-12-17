//! # Ignit Shadow
//!
//! Shadow-map data layout and rendering for point, spot, and directional lights.
//!
//! [`ShadowCaster`] is an ECS component attached to a light entity to opt it
//! into shadow casting and to tune its resolution, bias, and cascade settings.
//! Each frame the app extracts a [`ShadowLightInfo`] per caster and
//! [`ShadowRenderer`] rasterises depth maps into a 2D layer array (directional
//! cascades and spot lights) and a cube array (point lights). The per-slot
//! uniform payload and per-light lookup table live in [`ShadowGpuData`] and
//! [`ShadowSlotData`], which mirror the WGSL `ShadowData`/`ShadowSlot` structs.
//!
//! The renderer grows its depth arrays on demand and reuses cached depth data
//! for lights that did not change, so callers pass the set of dirty light
//! store indices to [`ShadowRenderer::render`].

mod descriptor;
pub use descriptor::*;

mod renderer;
pub use renderer::*;
