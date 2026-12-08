// Screen-space reflection composite.
//
// The trace runs at full resolution, so this pass is a 1:1 add with a small
// depth-aware 3x3 blend to soften reflection silhouettes. It writes a fresh
// full-resolution HDR target, so no signed blending is required and the
// destination can be `Rg11b10Ufloat` on adapters that prefer it.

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
@group(0) @binding(2) var depth_texture: texture_depth_2d;
@group(0) @binding(3) var<uniform> params: ReflectionParams;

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
    let max_pixel = size - vec2<i32>(1);
    let pixel = clamp(vec2<i32>(in.position.xy), vec2<i32>(0), max_pixel);
    let color = textureLoad(scene_color_texture, pixel, 0);
    let depth = textureLoad(depth_texture, pixel, 0);

    // Sky pixels have no reflection of their own.
    if (depth >= 1.0) {
        return color;
    }

    let center_depth = linearize_depth(depth);
    let tolerance = max(0.05, center_depth * 0.02);

    var delta = vec3<f32>(0.0);
    var taps = 0u;
    for (var y: i32 = -1; y <= 1; y = y + 1) {
        for (var x: i32 = -1; x <= 1; x = x + 1) {
            let tap_pixel = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), max_pixel);
            let tap_depth = textureLoad(depth_texture, tap_pixel, 0);
            if (tap_depth >= 1.0) {
                continue;
            }
            let tap_linear = linearize_depth(tap_depth);
            if (abs(tap_linear - center_depth) > tolerance) {
                continue;
            }
            // The trace stores premultiplied delta in RGB and coverage in
            // alpha; averaging the delta over similar-depth neighbours softens
            // reflection edges without bleeding across silhouettes.
            delta = delta + textureLoad(raw_reflection, tap_pixel, 0).rgb;
            taps = taps + 1u;
        }
    }

    return vec4<f32>(
        max(color.rgb + delta / f32(max(taps, 1u)), vec3<f32>(0.0)),
        1.0,
    );
}
