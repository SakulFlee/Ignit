// Copies the screen-space cloud shadow transmittance texture into the storage
// buffer sampled by the PBR lighting shaders on the next frame.
//
// Buffer layout: [width, height, factor0, factor1, ...].

@group(0) @binding(0) var shadow_texture: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> cloud_shadow_data: array<f32>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dimensions = textureDimensions(shadow_texture);
    if (id.x >= dimensions.x || id.y >= dimensions.y) {
        return;
    }
    if (id.x == 0u && id.y == 0u) {
        cloud_shadow_data[0] = f32(dimensions.x);
        cloud_shadow_data[1] = f32(dimensions.y);
    }
    let value = textureLoad(shadow_texture, vec2<i32>(id.xy), 0).r;
    cloud_shadow_data[2u + id.y * dimensions.x + id.x] = value;
}
