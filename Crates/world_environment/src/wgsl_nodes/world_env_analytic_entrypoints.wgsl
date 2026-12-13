// World environment analytic skybox — entrypoint bodies.
//
// Expects the following to be defined by engine/math library nodes:
//   - CameraUniform (binding 0)
//   - SkyParams (binding 14)
//   - sky_color (takes individual params, NOT the struct — avoids Adreno bug)
//   - VertexOutput
//   - aces_tone_map

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(14) var<uniform> sky_params: SkyParams;

@vertex
fn entrypoint_vertex(
    @builtin(vertex_index) id: u32,
) -> VertexOutput {
    let uv = vec2<f32>(vec2<u32>(
        id & 1u,
        (id >> 1u) & 1u,
    ));

    var out: VertexOutput;
    out.clip_position = vec4(uv * 4.0 - 1.0, 1.0, 1.0);
    out.frag_position = out.clip_position;
    return out;
}

@fragment
fn entrypoint_fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let view_position = camera.perspective_projection_invert * in.clip_position;
    let view_ray_direction = view_position.xyz / view_position.w;
    var ray_direction = normalize((camera.view_projection_transposed * vec4(view_ray_direction, 0.0)).xyz);

    // Decompose SkyParams into individual arguments to avoid the Adreno
    // Vulkan driver bug where large struct-by-value args are miscompiled.
    var world_environment_sample = sky_color(
        ray_direction,
        sky_params.sun_direction,
        sky_params.sun_angular_radius,
        sky_params.sun_intensity,
        sky_params.moon_angular_radius,
        sky_params.moon_intensity,
        sky_params.star_intensity,
        sky_params.star_density,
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

    // Analytic cloud deck. `sky_color` already applied `exposure`, so the
    // cloud radiance is built in the same exposed space.
    let cloud = cloud_layer(
        ray_direction,
        camera.position,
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
        world_environment_sample,
    );
    world_environment_sample = mix(
        world_environment_sample,
        cloud.rgb,
        cloud.a,
    );

    // Linear HDR. Tonemapping and gamma are applied by the post pass.
    return vec4<f32>(world_environment_sample, 1.0);
}
