use std::time::Duration;

use ignit_renderer::{AntiAliasing, SmaaQuality};
use winit::dpi::{PhysicalSize, Size};

/// Startup configuration for the application window, pacing, and rendering.
///
/// Passed to [`App::liftoff`](crate::App::liftoff) or
/// [`ModuleRuntime::liftoff`](crate::ModuleRuntime::liftoff). Most fields seed
/// the runtime [`RenderSettings`](crate::RenderSettings) resource during module
/// setup; the debug UI and gameplay can change those values at runtime.
///
/// # Example
///
/// ```
/// use ignit_app::AppSettings;
///
/// let settings = AppSettings::default();
/// assert_eq!(settings.name, "Ignit App");
/// assert!(settings.vsync_enabled);
/// assert_eq!(settings.target_fps, 60);
/// ```
#[derive(Debug, Clone)]
pub struct AppSettings {
    /// Window title shown in the title bar and task switcher.
    pub name: String,
    /// Initial inner window size in logical or physical pixels.
    pub size: Size,
    /// Present with VSync.
    ///
    /// Enabled by default. The shipped templates and examples inherit this
    /// value instead of overriding it; set [`Self::present_mode`] to benchmark
    /// a specific pacing mode.
    pub vsync_enabled: bool,
    /// Start the window in exclusive fullscreen.
    ///
    /// Falls back to borderless fullscreen when the platform exposes no
    /// exclusive video mode (for example on Wayland). Android and iOS are
    /// always fullscreen and ignore this flag.
    pub fullscreen: bool,
    /// Optional explicit present mode. `None` uses `AutoVsync`/`AutoNoVsync`
    /// according to `vsync_enabled`. Useful for testing compositor and
    /// driver pacing.
    pub present_mode: Option<wgpu::PresentMode>,
    /// Optional frame-rate cap when VSync is disabled. `None` is uncapped;
    /// VSync takes precedence when enabled.
    pub fps_limit: Option<u32>,
    /// Startup internal 3D render scale. See
    /// [`RenderSettings::render_scale`](crate::RenderSettings::render_scale).
    pub render_scale: f32,
    /// Automatically tune the render scale to hold [`Self::target_fps`].
    ///
    /// Disabled by default on desktop so rendering is unchanged. Enabled by
    /// default on Android and iOS, where a stable frame rate matters more than
    /// native-resolution rendering.
    pub adaptive_render_scale: bool,
    /// Frame-rate target used by adaptive render scaling.
    pub target_fps: u32,
    /// Lower bound for adaptive render scaling.
    pub min_render_scale: f32,
    /// Upper bound for adaptive render scaling.
    pub max_render_scale: f32,
    /// 3D scene anti-aliasing. 2D/UI overlays are always rendered after the
    /// post chain and are not affected.
    ///
    /// This is the startup value; insert or change [`crate::RenderSettings`]
    /// to change anti-aliasing at runtime.
    pub anti_aliasing: AntiAliasing,
    /// Quality preset used when `anti_aliasing` is [`AntiAliasing::Smaa`].
    pub smaa_quality: SmaaQuality,
    /// Exposure multiplier applied before the tonemap curve.
    pub exposure: f32,
    /// Whether HDR glare is sampled during tonemapping.
    pub bloom_enabled: bool,
    /// HDR brightness above which scene glare starts to contribute.
    pub bloom_threshold: f32,
    /// Strength of the sampled glare.
    pub bloom_intensity: f32,
    /// Whether positional lights contribute screen-space glare.
    pub light_glare: bool,
    /// Contrast applied after the tonemap curve (1.0 is neutral).
    pub contrast: f32,
    /// Use deferred lighting for opaque PBR models.
    pub deferred_enabled: bool,
    /// Use reflections for deferred opaque surfaces.
    ///
    /// Requires deferred rendering; forward-only frames ignore it. Off by
    /// default because the trace costs time and an extra HDR target even when
    /// no visible material is reflective. This is the master switch: when a
    /// `PlanarReflectionSettings` resource is present, the planar mirror passes
    /// run only while this is enabled.
    pub reflections_enabled: bool,
    /// Scale factor for the reflected contribution.
    ///
    /// `1.0` fully replaces the environment specular term where a reflection
    /// ray hits; lower values blend toward the image-based reflection.
    pub reflection_intensity: f32,
    /// Add a sub-LSB output dither to the tonemap so smooth gradients do not
    /// band at 8-bit. On by default; the Rendering panel can toggle it live.
    pub dither: bool,
    /// Whether positional light glare gets diffraction stars.
    pub glare_stars: bool,
    /// Number of points on the star (4, 6, or 8).
    pub glare_star_arms: u32,
    /// Star intensity near the light core.
    pub glare_star_inner: f32,
    /// Star intensity toward the arm tips.
    pub glare_star_outer: f32,
    /// Arm length as a multiple of the glare radius.
    pub glare_star_length: f32,
    /// Number of consecutive back-presses (within `back_exit_window`) that
    /// quit the app. `0` disables the behavior entirely, leaving back input
    /// fully up to the app.
    pub back_presses_to_exit: u8,
    /// Time window in which consecutive back-presses must arrive to trigger
    /// an exit. Only used when `back_presses_to_exit > 0`.
    pub back_exit_window: Duration,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            name: "Ignit App".into(),
            size: PhysicalSize::new(1280, 720).into(),
            vsync_enabled: true,
            fullscreen: true,
            present_mode: None,
            fps_limit: None,
            render_scale: 1.0,
            adaptive_render_scale: cfg!(any(target_os = "android", target_os = "ios")),
            target_fps: 60,
            min_render_scale: 0.25,
            max_render_scale: 1.0,
            anti_aliasing: AntiAliasing::Fxaa,
            smaa_quality: SmaaQuality::default(),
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
            back_presses_to_exit: 0,
            back_exit_window: Duration::from_secs(2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AppSettings;

    #[test]
    fn vsync_is_enabled_by_default() {
        let settings = AppSettings::default();

        assert!(settings.vsync_enabled);
        assert!(settings.present_mode.is_none());
    }
}
