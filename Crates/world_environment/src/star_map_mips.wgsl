// 2×2 box mip generation for the upper-hemisphere star map.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;

@compute
@workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst);
    if gid.x >= dims.x || gid.y >= dims.y {
        return;
    }

    let max_xy = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    let base = vec2<i32>(gid.xy) * 2;
    let c00 = textureLoad(src, clamp(base, vec2<i32>(0), max_xy), 0);
    let c10 = textureLoad(src, clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_xy), 0);
    let c01 = textureLoad(src, clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_xy), 0);
    let c11 = textureLoad(src, clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_xy), 0);
    textureStore(dst, gid.xy, (c00 + c10 + c01 + c11) * 0.25);
}
