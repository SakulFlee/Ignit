struct SkyParams {
    sun_direction: vec3<f32>,
    _pad0: f32,
    sun_angular_radius: f32,
    sun_intensity: f32,
    moon_angular_radius: f32,
    moon_intensity: f32,
    star_intensity: f32,
    star_density: f32,
    exposure: f32,
    environment_mode: f32,
    ground_albedo: vec3<f32>,
    _pad2: f32,
    day_zenith: vec3<f32>,
    day_horizon: vec3<f32>,
    night_zenith: vec3<f32>,
    night_horizon: vec3<f32>,
    twilight: vec3<f32>,
    sun_color: vec3<f32>,
    moon_color: vec3<f32>,
    // Analytic cloud deck. Keep in sync with `CloudLayerParameters` and
    // `WorldEnvironment::make_sky_parameters_data`.
    cloud_a: vec4<f32>, // coverage, softness, density, scale
    cloud_b: vec4<f32>, // altitude, offset x, offset y, detail
    cloud_lit: vec3<f32>, // sun-lit colour
    cloud_sun: f32,    // direct sun strength
    cloud_shadow: vec3<f32>, // shaded colour
    _pad3: f32,
    // Cloud animation: wind velocity (noise cells/s), evolution speed, clock.
    cloud_wind: vec4<f32>,
}
