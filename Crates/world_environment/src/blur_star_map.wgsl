// Small Gaussian blur for the upper-hemisphere star map.
//
// The star field is sub-texel; supersampling captures its energy but leaves
// blocky edges. A one-texel Gaussian turns each star into a soft point. The
// angular blur is much smaller than the old 1024² cubemap blur because the map
// has far more texels per degree.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;

const SIGMA: f32 = 1.0;

@compute
@workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst);
    if gid.x >= dims.x || gid.y >= dims.y {
        return;
    }

    let max_xy = vec2<i32>(dims) - vec2<i32>(1);
    var sum = vec4<f32>(0.0);
    var total_weight = 0.0;
    for (var dy: i32 = -2; dy <= 2; dy = dy + 1) {
        for (var dx: i32 = -2; dx <= 2; dx = dx + 1) {
            let pixel = clamp(
                vec2<i32>(gid.xy) + vec2<i32>(dx, dy),
                vec2<i32>(0),
                max_xy,
            );
            let distance_sq = f32(dx * dx + dy * dy);
            let weight = exp(-distance_sq / (2.0 * SIGMA * SIGMA));
            sum += textureLoad(src, pixel, 0) * weight;
            total_weight += weight;
        }
    }

    textureStore(dst, gid.xy, sum / total_weight);
}
