// Screen-space reflection composite.
//
// Upsamples the half-resolution reflection delta with a depth-aware 5-tap
// filter and writes the full-resolution scene color that the post chain reads.
// The output target is a fresh HDR copy, so no signed blending is required and
// the destination can be `Rg11b10Ufloat` on adapters that prefer it.

struct ReflectionParams {
    full_size: vec2<f32>,
    half_size: vec2<f32>,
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
@group(0) @binding(1) var raw_sampler: sampler;
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var scene_color_texture: texture_2d<f32>;
@group(0) @binding(4) var<uniform> params: ReflectionParams;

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

fn linearize_depth(z: f32) -> f32 {
    if (params.is_perspective > 0.5) {
        let denominator = max(params.far - z * (params.far - params.near), 1.0e-6);
        return (params.near * params.far) / denominator;
    }
    return params.near + z * (params.far - params.near);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<i32>(params.full_size);
    let pixel = clamp(vec2<i32>(in.position.xy), vec2<i32>(0), size - vec2<i32>(1));
    let color = textureLoad(scene_color_texture, pixel, 0);
    let depth = textureLoad(depth_texture, pixel, 0);

    // Sky and non-reflective pixels have no reflection delta.
    if (depth >= 1.0) {
        return color;
    }

    let center_depth = linearize_depth(depth);
    let inv_size = vec2<f32>(1.0) / params.full_size;
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) * inv_size;

    var offsets = array<vec2<i32>, 5>(
        vec2<i32>(0, 0),
        vec2<i32>(1, 0),
        vec2<i32>(-1, 0),
        vec2<i32>(0, 1),
        vec2<i32>(0, -1),
    );
    var weights = array<f32, 5>(2.0, 1.0, 1.0, 1.0, 1.0);

    var delta = vec3<f32>(0.0);
    var total_weight = 0.0;

    for (var i: u32 = 0u; i < 5u; i = i + 1u) {
        let tap_pixel = clamp(pixel + offsets[i], vec2<i32>(0), size - vec2<i32>(1));
        let tap_depth = textureLoad(depth_texture, tap_pixel, 0);
        if (tap_depth >= 1.0) {
            continue;
        }

        // Reject taps that belong to a different surface depth so reflection
        // edges do not bleed across silhouettes.
        let tap_linear = linearize_depth(tap_depth);
        let difference = abs(tap_linear - center_depth) / max(center_depth * 0.05, 0.05);
        let filter_weight = weights[i] / (1.0 + difference * difference * 4.0);

        let tap_uv = uv + vec2<f32>(offsets[i]) * inv_size;
        let tap = textureSampleLevel(raw_reflection, raw_sampler, tap_uv, 0.0);
        // The trace stores premultiplied delta in RGB and coverage in alpha.
        // Normalizing by the coverage weights keeps missed rays from dimming a
        // reflection that neighbouring rays did find.
        delta = delta + tap.rgb * filter_weight;
        total_weight = total_weight + tap.a * filter_weight;
    }

    if (total_weight <= 0.0) {
        return color;
    }

    return vec4<f32>(max(color.rgb + delta / total_weight, vec3<f32>(0.0)), 1.0);
}
