// Upper-hemisphere star map.
//
// A full cubemap spends half its texels on the lower hemisphere, which the
// night sky never shows. This equirectangular map covers only y >= 0:
// u = longitude / 2π + 0.5, v = y (horizon at 0, zenith at 1).
//
// The map is generated once for dynamic generated skies and sampled for both
// reflections (with mips) and the analytic skybox's star term.

@group(0) @binding(0) var<uniform> params: SkyParams;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> tile_offset: vec4<u32>;


@compute
@workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst);
    let pixel = tile_offset.xy + gid.xy;
    if pixel.x >= dims.x || pixel.y >= dims.y {
        return;
    }

    let size = vec2<f32>(dims);
    var stars = vec3<f32>(0.0);

    // Supersample each texel because the star core is only a few texels wide.
    for (var j: u32 = 0u; j < 8u; j = j + 1u) {
        for (var i: u32 = 0u; i < 8u; i = i + 1u) {
            let u = (f32(pixel.x) + (f32(i) + 0.5) / 8.0) / size.x;
            let v = (f32(pixel.y) + (f32(j) + 0.5) / 8.0) / size.y;
            let phi = (u - 0.5) * TWO_PI;
            let y = v;
            let r = sqrt(max(1.0 - y * y, 0.0));
            let direction = vec3<f32>(r * cos(phi), y, r * sin(phi));
            stars += star_color(direction, params.star_density);
        }
    }

    textureStore(dst, pixel, vec4<f32>(stars / 64.0, 1.0));
}
