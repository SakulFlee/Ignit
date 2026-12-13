@group(0) @binding(14) var<uniform> sky_params: SkyParams;
@group(0) @binding(15) var star_map: texture_2d<f32>;
@group(0) @binding(16) var star_map_sampler: sampler;

/// Samples the specular environment for a reflection direction.
///
/// For a full environment cubemap (`environment_mode == 0`), this is a plain
/// prefiltered cube fetch. For a dynamic generated sky (`environment_mode ==
/// 1`), the upper-hemisphere star map supplies the stars and the gradient and
/// moving sun/moon are evaluated analytically from `sky_params`, with the discs
/// widened to approximate the roughness lobe.
fn sample_environment_specular(
    environment_map: texture_cube<f32>,
    environment_sampler: sampler,
    direction: vec3<f32>,
    roughness: f32,
    mip_level: f32,
) -> vec3<f32> {
    if (sky_params.environment_mode < 0.5) {
        return textureSampleLevel(
            environment_map,
            environment_sampler,
            direction,
            mip_level,
        ).rgb;
    }

    // Stars live on the upper-hemisphere map. Directions below the horizon
    // show the ground, not stars.
    let night = 1.0 - smoothstep(-0.1, 0.25, sky_params.sun_direction.y);
    var star_radiance = vec3<f32>(0.0);
    if (direction.y > 0.0) {
        let longitude = atan2(direction.z, direction.x) / 6.28318530718 + 0.5;
        let uv = vec2<f32>(longitude, clamp(direction.y, 0.0, 1.0));
        let star_mip = roughness * roughness
            * f32(textureNumLevels(star_map) - 1u);
        let stars = textureSampleLevel(
            star_map,
            star_map_sampler,
            uv,
            star_mip,
        ).rgb;
        star_radiance = stars * sky_params.star_intensity * night * 0.8;
    }

    // Widen the sun/moon to roughly the roughness footprint and conserve
    // their energy. This replaces the baked disc that used to move through
    // the specular cube.
    let spread = roughness * 0.35;
    let sun_radius_sq = sky_params.sun_angular_radius * sky_params.sun_angular_radius;
    let sun_radius = sqrt(sun_radius_sq + spread * spread);
    let sun_scale = sun_radius_sq / max(sun_radius * sun_radius, 1.0e-8);
    let moon_radius_sq = sky_params.moon_angular_radius * sky_params.moon_angular_radius;
    let moon_radius = sqrt(moon_radius_sq + spread * spread);
    let moon_scale = moon_radius_sq / max(moon_radius * moon_radius, 1.0e-8);

    let gradient = sky_color(
        direction,
        sky_params.sun_direction,
        sun_radius,
        sky_params.sun_intensity * sun_scale,
        moon_radius,
        sky_params.moon_intensity * moon_scale,
        sky_params.star_intensity,
        0.0, // Stars are sampled from the static cube above.
        sky_params.exposure,
        sky_params.ground_albedo,
        sky_params.day_zenith,
        sky_params.day_horizon,
        sky_params.night_zenith,
        sky_params.night_horizon,
        sky_params.twilight,
        sky_params.sun_color,
        sky_params.moon_color,
    );

    // Reflections use a world-anchored deck (origin) instead of the camera
    // position: the specular lobe should not slide with the viewer.
    let cloud = cloud_layer(
        direction,
        vec3<f32>(0.0),
        sky_params.exposure,
        sky_params.cloud_a.x,
        sky_params.cloud_a.y,
        sky_params.cloud_a.z,
        sky_params.cloud_a.w,
        sky_params.cloud_b.x,
        vec2<f32>(sky_params.cloud_b.y, sky_params.cloud_b.z),
        sky_params.cloud_motion,
        sky_params.cloud_b.w,
        sky_params.cloud_lit,
        sky_params.cloud_shadow,
        sky_params.cloud_sun,
        sky_params.sun_direction,
        sky_params.sun_color,
        gradient,
    );
    return mix(gradient, cloud.rgb, cloud.a) + star_radiance;
}
