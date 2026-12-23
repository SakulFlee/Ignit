struct CameraUniform {
    position: vec3<f32>,
    view_projection_matrix: mat4x4<f32>,
    perspective_view_projection_matrix: mat4x4<f32>,
    view_projection_transposed: mat4x4<f32>,
    perspective_projection_invert: mat4x4<f32>,
    global_gamma: f32,
};

struct MarkerParams {
    viewport_px: vec2<f32>,
    line_width_px: f32,
    marker_size_px: f32,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> params: MarkerParams;

struct MarkerInput {
    @location(0) position: vec3<f32>,
    @location(1) color_kind: vec4<f32>,
};

struct MarkerOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) kind: f32,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(input: MarkerInput, @builtin(vertex_index) vertex_index: u32) -> MarkerOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex_index];
    var output: MarkerOutput;
    output.color = input.color_kind.rgb;
    output.kind = input.color_kind.a;
    output.uv = corner;
    let clip = camera.perspective_view_projection_matrix * vec4<f32>(input.position, 1.0);
    if (clip.w <= 0.0001) {
        output.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return output;
    }
    let viewport = max(params.viewport_px, vec2<f32>(1.0, 1.0));
    let center = (clip.xy / clip.w) * viewport * 0.5;
    let pixel = center + corner * (params.marker_size_px * 0.5);
    output.clip_position = vec4<f32>(pixel / (viewport * 0.5), 0.0, 1.0);
    return output;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1.0e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_box(p: vec2<f32>, half_size: vec2<f32>) -> f32 {
    let d = abs(p) - half_size;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

fn icon_distance(p: vec2<f32>, kind: f32) -> f32 {
    let stroke = 0.075;
    var d = 1.0;
    if (kind < 0.5) {
        // Point/omni light: light bulb with rays all around.
        let bulb_center = vec2<f32>(0.0, 0.08);
        let glass = abs(length(p - bulb_center) - 0.22) - stroke;
        let neck_left = sd_segment(p, vec2<f32>(-0.12, -0.10), vec2<f32>(-0.10, -0.28)) - stroke;
        let neck_right = sd_segment(p, vec2<f32>(0.12, -0.10), vec2<f32>(0.10, -0.28)) - stroke;
        let base = sd_box(p - vec2<f32>(0.0, -0.34), vec2<f32>(0.15, 0.055));
        d = min(min(glass, min(neck_left, neck_right)), base);
        for (var index: u32 = 0u; index < 8u; index = index + 1u) {
            if (index == 6u) {
                continue;
            }
            let angle = f32(index) * 0.7853981633974483;
            let dir = vec2<f32>(cos(angle), sin(angle));
            let ray = sd_segment(
                p,
                bulb_center + dir * 0.43,
                bulb_center + dir * 0.65,
            ) - stroke;
            d = min(d, ray);
        }
    } else if (kind < 1.5) {
        // Directional light: "|->" symbol.
        let bar = sd_segment(p, vec2<f32>(-0.58, -0.38), vec2<f32>(-0.58, 0.38)) - (stroke + 0.01);
        let shaft = sd_segment(p, vec2<f32>(-0.40, 0.0), vec2<f32>(0.44, 0.0)) - (stroke + 0.01);
        let upper = sd_segment(p, vec2<f32>(0.14, 0.38), vec2<f32>(0.64, 0.0)) - (stroke + 0.01);
        let lower = sd_segment(p, vec2<f32>(0.14, -0.38), vec2<f32>(0.64, 0.0)) - (stroke + 0.01);
        d = min(bar, min(shaft, min(upper, lower)));
    } else if (kind < 2.5) {
        // Spot light: flashlight silhouette with a short beam.
        let handle = sd_box(p - vec2<f32>(-0.36, 0.0), vec2<f32>(0.24, 0.12));
        let t = clamp((p.x + 0.14) / 0.28, 0.0, 1.0);
        let half_height = mix(0.12, 0.32, t);
        let side = abs(p.y) - half_height;
        let cap = max(-0.14 - p.x, p.x - 0.14);
        let head = max(side, cap);
        let beam = sd_segment(p, vec2<f32>(0.30, 0.0), vec2<f32>(0.62, 0.0)) - stroke;
        let beam_upper = sd_segment(p, vec2<f32>(0.30, 0.22), vec2<f32>(0.56, 0.40)) - stroke;
        let beam_lower = sd_segment(p, vec2<f32>(0.30, -0.22), vec2<f32>(0.56, -0.40)) - stroke;
        d = min(min(handle, head), min(beam, min(beam_upper, beam_lower)));
    } else if (kind < 3.5) {
        // Audio source: speaker silhouette with sound waves.
        let body = sd_box(p - vec2<f32>(-0.44, 0.0), vec2<f32>(0.12, 0.13));
        let t = clamp((p.x + 0.32) / 0.18, 0.0, 1.0);
        let half_height = mix(0.13, 0.38, t);
        let side = abs(p.y) - half_height;
        let cap = max(-0.32 - p.x, p.x + 0.14);
        let speaker = min(body, max(side, cap));
        let wave_center = vec2<f32>(-0.10, 0.0);
        let q = p - wave_center;
        let wave_inner = max(
            abs(length(q) - 0.18) - stroke,
            0.18 * 0.70 - q.x,
        );
        let wave_middle = max(
            abs(length(q) - 0.39) - stroke,
            0.39 * 0.70 - q.x,
        );
        let wave_outer = max(
            abs(length(q) - 0.60) - stroke,
            0.60 * 0.70 - q.x,
        );
        d = min(speaker, min(wave_inner, min(wave_middle, wave_outer)));
    } else {
        // Audio listener: target ring.
        let ring = abs(length(p) - 0.40) - stroke;
        let center = length(p) - 0.15;
        d = min(ring, center);
    }
    return d;
}

@fragment
fn fs_main(input: MarkerOutput) -> @location(0) vec4<f32> {
    let px_per_unit = max(params.marker_size_px * 0.5, 1.0);
    let distance = icon_distance(input.uv, input.kind);
    let icon_alpha = clamp(0.5 - distance * px_per_unit, 0.0, 1.0);
    let halo_alpha = clamp(0.5 - (distance - 0.055) * px_per_unit, 0.0, 1.0) * 0.55;
    if (icon_alpha <= 0.001 && halo_alpha <= 0.001) {
        discard;
    }

    // A subtle dark outline keeps the symbol readable without an opaque badge.
    let halo_rgb = vec3<f32>(0.02, 0.025, 0.04);
    let final_alpha = icon_alpha + halo_alpha * (1.0 - icon_alpha);
    let final_rgb_premult =
        input.color * icon_alpha + halo_rgb * halo_alpha * (1.0 - icon_alpha);
    return vec4<f32>(final_rgb_premult / max(final_alpha, 0.0001), final_alpha);
}
