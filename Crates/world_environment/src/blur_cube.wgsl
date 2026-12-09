// Gaussian blur for the static star cubemap.
//
// The star field is sub-texel at the cubemap resolution. Generating the cube
// with supersampling captures the energy, but individual stars can still land
// on one or two texels and look like broken confetti. A small Gaussian makes
// the reflected star field read as soft round points without touching the
// direct analytic skybox, which stays sharp.

@group(0) @binding(0) var src: texture_2d_array<f32>;
@group(0) @binding(1) var dst: texture_storage_2d_array<rgba16float, write>;

const SIGMA: f32 = 1.5;

@compute
@workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(src).xy;
    if gid.x >= dims.x || gid.y >= dims.y {
        return;
    }

    let max_xy = vec2<i32>(dims) - vec2<i32>(1);
    var sum = vec4<f32>(0.0);
    var total_weight = 0.0;
    for (var dy: i32 = -3; dy <= 3; dy = dy + 1) {
        for (var dx: i32 = -3; dx <= 3; dx = dx + 1) {
            let pixel = clamp(
                vec2<i32>(gid.xy) + vec2<i32>(dx, dy),
                vec2<i32>(0),
                max_xy,
            );
            let distance_sq = f32(dx * dx + dy * dy);
            let weight = exp(-distance_sq / (2.0 * SIGMA * SIGMA));
            sum += textureLoad(src, pixel, i32(gid.z), 0) * weight;
            total_weight += weight;
        }
    }

    textureStore(dst, gid.xy, gid.z, sum / total_weight);
}
