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
        // Point light: sun with omnidirectional rays.
        d = length(p) - 0.21;
        for (var index: u32 = 0u; index < 8u; index = index + 1u) {
            let angle = f32(index) * 0.7853981633974483;
            let dir = vec2<f32>(cos(angle), sin(angle));
            d = min(d, sd_segment(p, dir * 0.40, dir * 0.68) - stroke);
        }
    } else if (kind < 1.5) {
        // Directional light: straight arrow.
        let shaft = sd_segment(p, vec2<f32>(-0.55, 0.0), vec2<f32>(0.40, 0.0)) - (stroke + 0.02);
        let upper = sd_segment(p, vec2<f32>(0.12, 0.34), vec2<f32>(0.58, 0.0)) - (stroke + 0.02);
        let lower = sd_segment(p, vec2<f32>(0.12, -0.34), vec2<f32>(0.58, 0.0)) - (stroke + 0.02);
        d = min(shaft, min(upper, lower));
    } else if (kind < 2.5) {
        // Spot light: lamp head with a widening beam.
        let lamp = sd_box(p - vec2<f32>(-0.46, 0.0), vec2<f32>(0.13, 0.28));
        let center_ray = sd_segment(p, vec2<f32>(-0.22, 0.0), vec2<f32>(0.56, 0.0)) - stroke;
        let upper_ray = sd_segment(p, vec2<f32>(-0.22, 0.20), vec2<f32>(0.52, 0.54)) - stroke;
        let lower_ray = sd_segment(p, vec2<f32>(-0.22, -0.20), vec2<f32>(0.52, -0.54)) - stroke;
        d = min(lamp, min(center_ray, min(upper_ray, lower_ray)));
    } else if (kind < 3.5) {
        // Audio source: classic speaker silhouette.
        let body = sd_box(p - vec2<f32>(-0.21, 0.0), vec2<f32>(0.13, 0.15));
        let t = clamp((p.x + 0.08) / 0.42, 0.0, 1.0);
        let half_height = mix(0.15, 0.44, t);
        let side = abs(p.y) - half_height;
        let cap = max(-0.08 - p.x, p.x - 0.34);
        d = min(body, max(side, cap));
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
    let radius = length(input.uv);
    let px_per_unit = max(params.marker_size_px * 0.5, 1.0);
    let badge = clamp((0.92 - radius) * px_per_unit + 0.5, 0.0, 1.0);
    let border = clamp((0.085 - abs(radius - 0.91)) * px_per_unit + 0.5, 0.0, 1.0);
    let distance = icon_distance(input.uv, input.kind);
    let icon_alpha = clamp(0.5 - distance * px_per_unit, 0.0, 1.0);

    let background_rgb = vec3<f32>(0.035, 0.045, 0.065);
    let bg_alpha = badge * 0.72;
    let bg_rgb_premult = background_rgb * bg_alpha;
    let border_alpha = border * 0.65;
    let under_alpha = border_alpha + bg_alpha * (1.0 - border_alpha);
    let under_rgb_premult = input.color * border_alpha + bg_rgb_premult * (1.0 - border_alpha);
    let final_alpha = icon_alpha + under_alpha * (1.0 - icon_alpha);
    if (final_alpha <= 0.001) {
        discard;
    }
    let final_rgb_premult =
        input.color * icon_alpha + under_rgb_premult * (1.0 - icon_alpha);
    return vec4<f32>(final_rgb_premult / max(final_alpha, 0.0001), final_alpha);
}
