//! Runtime rendering controls shared by the app runtime and the debug UI.

use ignit_renderer::{AntiAliasing, DebugChannels, DebugView, SmaaQuality};

use crate::render_scale::MAX_RENDER_SCALE;

/// Renderer settings that can be changed while the app is running.
///
/// [`ModuleRuntime`](crate::ModuleRuntime) applies this resource before every
/// redraw. Insert it during module setup to override the startup
/// [`AppSettings`](crate::AppSettings), or mutate it from a system or panel.
///
/// # Example
///
/// ```
/// use ignit_app::RenderSettings;
///
/// let mut settings = RenderSettings::default();
/// settings.render_scale = 0.75;
/// settings.exposure = 1.2;
/// assert_eq!(settings.render_scale, 0.75);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderSettings {
    /// Scale factor for the internal 3D render resolution.
    ///
    /// `1.0` renders at the surface resolution; `0.5` renders at half width
    /// and height (a quarter of the pixels) and upscales during tonemapping.
    /// 2D, UI, and text overlays always stay at native surface resolution.
    pub render_scale: f32,
    /// Automatically adjust [`Self::render_scale`] to hold
    /// [`Self::target_fps`].
    ///
    /// The runtime changes the scale at most once per one-second timing
    /// window. Manual scale changes disable this flag so an explicit choice is
    /// not immediately overwritten.
    pub adaptive_render_scale: bool,
    /// Desired frame rate for adaptive render scaling.
    ///
    /// Capped by the display refresh rate when it is known and by
    /// [`Self::fps_limit`] when a frame cap is configured and VSync is off.
    pub target_fps: u32,
    /// Optional frame-rate cap applied by the runtime limiter.
    ///
    /// Changing this at runtime takes effect on the next frame, so an Android
    /// device can be capped to a comparable rate without rebuilding. The cap
    /// is ignored while VSync is enabled, just like
    /// [`AppSettings::fps_limit`](crate::AppSettings::fps_limit).
    pub fps_limit: Option<u32>,
    /// Present with VSync.
    ///
    /// The runtime reconfigures the surface when this changes. An explicit
    /// [`AppSettings::present_mode`](crate::AppSettings::present_mode) still
    /// takes precedence over this preference.
    pub vsync_enabled: bool,
    /// Lower bound for adaptive render scaling.
    pub min_render_scale: f32,
    /// Upper bound for adaptive render scaling.
    pub max_render_scale: f32,
    /// 3D scene anti-aliasing mode.
    pub anti_aliasing: AntiAliasing,
    /// Quality preset used when `anti_aliasing` is [`AntiAliasing::Smaa`].
    pub smaa_quality: SmaaQuality,
    /// Display a raw render-stage buffer instead of the normal final image.
    pub debug_view: DebugView,
    /// Draw the render-stage tile atlas read by the debug UI's pipeline
    /// overview.
    ///
    /// The debug UI sets this while its Pipeline panel is open; leaving it off
    /// costs nothing.
    pub debug_overview: bool,
    /// Channels blended into colour debug views.
    pub debug_channels: DebugChannels,
    /// Exposure curve applied to HDR debug views before they reach an LDR
    /// target. `0.0` shows the raw clipped values.
    pub debug_exposure: f32,
    /// Bloom mip shown by [`DebugView::Bloom`].
    pub debug_bloom_mip: u32,
    /// Volumetric froxel slice shown by [`DebugView::Volumetrics`].
    pub debug_volume_slice: u32,
    /// Shadow-map array layer shown by the 2D shadow debug view.
    pub debug_shadow_layer: u32,
    /// Point-light cube face shown by the point-shadow debug view.
    pub debug_point_face: u32,
    /// Exposure multiplier applied before the tonemap curve.
    pub exposure: f32,
    /// Whether HDR glare is sampled during tonemapping.
    pub bloom_enabled: bool,
    /// HDR brightness above which glare starts to contribute.
    pub bloom_threshold: f32,
    /// Strength of the sampled glare.
    pub bloom_intensity: f32,
    /// Whether positional lights contribute screen-space glare.
    pub light_glare: bool,
    /// Contrast applied after the tonemap curve.
    pub contrast: f32,
    /// Use deferred lighting for opaque PBR models.
    pub deferred_enabled: bool,
    /// Use reflections for deferred opaque surfaces.
    ///
    /// Only deferred pixels participate. PBR roughness and Fresnel decide how
    /// strong the reflection is, so polished metals and low-roughness
    /// dielectrics reflect while matte surfaces keep their IBL response. This
    /// also gates the optional planar mirror pass.
    pub reflections_enabled: bool,
    /// Scale factor for the reflected contribution.
    pub reflection_intensity: f32,
    /// Add a sub-LSB output dither to the tonemap so smooth gradients do not
    /// band at 8-bit.
    pub dither: bool,
    /// Whether positional light glare gets diffraction stars.
    pub glare_stars: bool,
    /// Number of points on the star.
    pub glare_star_arms: u32,
    /// Star intensity near the light core.
    pub glare_star_inner: f32,
    /// Star intensity toward the arm tips.
    pub glare_star_outer: f32,
    /// Arm length as a multiple of the glare radius.
    pub glare_star_length: f32,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            render_scale: 1.0,
            adaptive_render_scale: cfg!(any(target_os = "android", target_os = "ios")),
            target_fps: 60,
            fps_limit: None,
            vsync_enabled: true,
            min_render_scale: 0.25,
            max_render_scale: MAX_RENDER_SCALE,
            anti_aliasing: AntiAliasing::Fxaa,
            smaa_quality: SmaaQuality::default(),
            debug_view: DebugView::Off,
            debug_overview: false,
            debug_channels: DebugChannels::RGB,
            debug_exposure: 1.0,
            debug_bloom_mip: 0,
            debug_volume_slice: 0,
            debug_shadow_layer: 0,
            debug_point_face: 0,
            exposure: 1.0,
            bloom_enabled: false,
            bloom_threshold: 4.0,
            bloom_intensity: 0.65,
            light_glare: false,
            contrast: 1.0,
            deferred_enabled: true,
            reflections_enabled: false,
            reflection_intensity: 1.0,
            dither: true,
            glare_stars: true,
            glare_star_arms: 8,
            glare_star_inner: 0.05,
            glare_star_outer: 0.0,
            glare_star_length: 10.0,
        }
    }
}
