// Composite the raymarched cloud result over HDR scene color and apply the
// cloud-shadow transmittance to geometry. Writes a fresh target so scene color
// stays readable while the cloud pass result is sampled.

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var cloud_result: texture_2d<f32>;
@group(0) @binding(2) var cloud_shadow_texture: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> VertexOutput {
    let uv = vec2<f32>(
        f32((id << 1u) & 2u),
        f32(id & 2u),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(scene_color));
    let pixel = clamp(vec2<i32>(in.position.xy), vec2<i32>(0), size - vec2<i32>(1));
    let scene = textureLoad(scene_color, pixel, 0);
    let cloud = textureLoad(cloud_result, pixel, 0);
    let shadow = textureLoad(cloud_shadow_texture, pixel, 0).r;

    // cloud.rgb is premultiplied in-scattering, cloud.a is transmittance.
    let colour = scene.rgb * shadow * cloud.a + cloud.rgb;
    return vec4<f32>(max(colour, vec3<f32>(0.0)), 1.0);
}
