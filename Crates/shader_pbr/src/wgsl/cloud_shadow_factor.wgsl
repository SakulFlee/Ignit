// Screen-space cloud-shadow transmittance written by the cloud pass.
//
// The storage buffer holds `[width, height, factor0, factor1, ...]`. The world
// bind group binds the previous frame's cloud shadow buffer for the main scene
// view (and a 1×1 unshadowed fallback for planar/probe views and when cloud
// shadows are inactive). Sampling is one storage read at the pixel being lit,
// so cloud shadows only attenuate directional sunlight and leave punctual
// lights and ambient light untouched.

@group(0) @binding(19) var<storage, read> cloud_shadow_data: array<f32>;

fn cloud_shadow_factor(pixel: vec2<f32>) -> f32 {
    let width = max(u32(cloud_shadow_data[0]), 1u);
    let height = max(u32(cloud_shadow_data[1]), 1u);
    let coord = min(
        vec2<u32>(max(pixel, vec2<f32>(0.0))),
        vec2<u32>(width - 1u, height - 1u),
    );
    return cloud_shadow_data[2u + coord.y * width + coord.x];
}
