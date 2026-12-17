// Screen-space reflection composite.
//
// The trace runs at full resolution, so this pass is an exact 1:1 add: scene
// color plus the reflection delta. It writes a fresh full-resolution HDR
// target, so no signed blending is required and the destination can be
// `Rg11b10Ufloat` on adapters that prefer it.

struct ReflectionParams {
    full_size: vec2<f32>,
    trace_size: vec2<f32>,
    near: f32,
    far: f32,
    is_perspective: f32,
    max_distance: f32,
    thickness: f32,
    roughness_fade_start: f32,
    roughness_fade_end: f32,
    intensity: f32,
    max_steps: u32,
    refine_steps: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var raw_reflection: texture_2d<f32>;
@group(0) @binding(1) var scene_color_texture: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ReflectionParams;
@group(0) @binding(3) var deferred_scene_color_texture: texture_2d<f32>;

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
    let size = vec2<i32>(params.full_size);
    let max_pixel = size - vec2<i32>(1);
    let pixel = clamp(vec2<i32>(in.position.xy), vec2<i32>(0), max_pixel);
    let color = textureLoad(scene_color_texture, pixel, 0);
    let deferred_color = textureLoad(deferred_scene_color_texture, pixel, 0);
    let reflection = textureLoad(raw_reflection, pixel, 0);

    // Forward opaque, transparent, and billboard draws happen after deferred
    // lighting and overwrite scene color without updating the G-buffer. If the
    // final pixel differs from the deferred snapshot, it is not a deferred
    // reflector and must keep its own lighting without the reflection delta.
    let unchanged = all(abs(color.rgb - deferred_color.rgb) <= vec3<f32>(1.0e-6));
    let delta = select(vec3<f32>(0.0), reflection.rgb, unchanged);

    // The trace stores premultiplied delta in RGB and coverage in alpha.
    return vec4<f32>(max(color.rgb + delta, vec3<f32>(0.0)), 1.0);
}
