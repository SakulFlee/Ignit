// Temporal anti-aliasing resolve.
//
// The scene is rendered with a per-frame subpixel camera jitter. This pass
// reprojects the previous frame's accumulated HDR color with the current
// depth buffer, rejects samples that land on different surfaces, clamps the
// history to the current 3x3 neighborhood, and blends the result back into a
// ping-pong history target. The history target written here is also the HDR
// input for the tonemap pass, so no separate resolve target is needed.

struct TaaParams {
    // Unjittered current inverse view-projection, used to reconstruct the
    // world position of the current sample.
    inverse_view_projection: mat4x4<f32>,
    // Unjittered previous inverse view-projection, used to reconstruct the
    // previous world position at the reprojected pixel.
    inverse_previous_view_projection: mat4x4<f32>,
    // Unjittered previous view-projection, used for reprojection.
    previous_view_projection: mat4x4<f32>,
    camera_position: vec4<f32>,
    // x = history valid, y = relative depth tolerance, z = current-frame
    // blend weight, w = unused.
    settings: vec4<f32>,
};

@group(0) @binding(0) var current_color: texture_2d<f32>;
@group(0) @binding(1) var current_depth: texture_depth_2d;
@group(0) @binding(2) var history_color: texture_2d<f32>;
@group(0) @binding(3) var history_depth: texture_2d<f32>;
@group(0) @binding(4) var<uniform> params: TaaParams;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

struct FragmentOutput {
    // Resolved HDR color. Doubles as the history for the next frame.
    @location(0) color: vec4<f32>,
    // Scene depth mirror, stored for next-frame disocclusion tests.
    @location(1) depth: f32,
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

fn current_size() -> vec2<u32> {
    return textureDimensions(current_color);
}

fn clamp_pixel(pixel: vec2<i32>, size: vec2<u32>) -> vec2<i32> {
    return clamp(pixel, vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
}

// `pixel` is a continuous pixel coordinate with pixel centers at `p + 0.5`
// and the origin at the top-left of the render target.
fn reconstruct_world(
    inverse_view_projection: mat4x4<f32>,
    pixel: vec2<f32>,
    depth: f32,
) -> vec3<f32> {
    let size = vec2<f32>(current_size());
    let ndc = vec2<f32>(
        (pixel.x / size.x) * 2.0 - 1.0,
        1.0 - (pixel.y / size.y) * 2.0,
    );
    let clip = vec4<f32>(ndc, depth, 1.0);
    let world = inverse_view_projection * clip;
    return world.xyz / world.w;
}

fn camera_distance(pixel: vec2<f32>, depth: f32) -> f32 {
    return distance(
        reconstruct_world(params.inverse_view_projection, pixel, depth),
        params.camera_position.xyz,
    );
}

// Bilinear tap of the previous-frame color at a continuous pixel coordinate.
// Texture loads keep this valid for non-filterable HDR formats such as
// `rg11b10ufloat`.
fn sample_history(coord: vec2<f32>) -> vec3<f32> {
    let size = textureDimensions(history_color);
    let max_pixel = vec2<i32>(size) - vec2<i32>(1);
    let sample_coord = coord - vec2<f32>(0.5);
    let base = floor(sample_coord);
    let frac = sample_coord - base;
    let base_pixel = vec2<i32>(base);

    let p00 = clamp(base_pixel, vec2<i32>(0), max_pixel);
    let p10 = clamp(base_pixel + vec2<i32>(1, 0), vec2<i32>(0), max_pixel);
    let p01 = clamp(base_pixel + vec2<i32>(0, 1), vec2<i32>(0), max_pixel);
    let p11 = clamp(base_pixel + vec2<i32>(1, 1), vec2<i32>(0), max_pixel);

    let c00 = textureLoad(history_color, p00, 0).rgb;
    let c10 = textureLoad(history_color, p10, 0).rgb;
    let c01 = textureLoad(history_color, p01, 0).rgb;
    let c11 = textureLoad(history_color, p11, 0).rgb;

    return mix(
        mix(c00, c10, frac.x),
        mix(c01, c11, frac.x),
        frac.y,
    );
}

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    let size = current_size();
    let size_f = vec2<f32>(size);
    let pixel = clamp_pixel(vec2<i32>(in.position.xy), size);
    let pixel_f = vec2<f32>(pixel) + 0.5;
    let current = textureLoad(current_color, pixel, 0);
    let depth = textureLoad(current_depth, pixel, 0);

    var out: FragmentOutput;
    out.depth = depth;

    // The skybox leaves the cleared far depth in place. Reprojecting it with
    // the previous camera is not meaningful, so keep the current sample and
    // avoid smearing the sky across camera rotations.
    let history_valid = params.settings.x > 0.5;
    if (!history_valid || depth >= 0.999999) {
        out.color = vec4<f32>(current.rgb, 1.0);
        return out;
    }

    let current_distance = camera_distance(pixel_f, depth);

    let world = reconstruct_world(params.inverse_view_projection, pixel_f, depth);
    let previous_clip = params.previous_view_projection * vec4<f32>(world, 1.0);
    if (previous_clip.w <= 1.0e-6) {
        out.color = vec4<f32>(current.rgb, 1.0);
        return out;
    }

    let previous_ndc = previous_clip.xyz / previous_clip.w;
    if (
        previous_ndc.x < -1.0 || previous_ndc.x > 1.0 ||
        previous_ndc.y < -1.0 || previous_ndc.y > 1.0 ||
        previous_ndc.z < 0.0 || previous_ndc.z > 1.0
    ) {
        out.color = vec4<f32>(current.rgb, 1.0);
        return out;
    }

    // Continuous previous pixel coordinate. The NDC y axis points up while
    // render-target rows grow downwards, so y is flipped here.
    let previous_pixel_f = vec2<f32>(
        (previous_ndc.x * 0.5 + 0.5) * size_f.x,
        (0.5 - previous_ndc.y * 0.5) * size_f.y,
    );

    // Disocclusion: reconstruct the previous world position at the
    // reprojected pixel and compare it with the current one. This is
    // projection-agnostic and avoids comparing distances measured from two
    // different camera positions.
    let previous_pixel = clamp_pixel(vec2<i32>(previous_pixel_f), size);
    let previous_depth = textureLoad(history_depth, previous_pixel, 0).r;
    let previous_world = reconstruct_world(
        params.inverse_previous_view_projection,
        previous_pixel_f,
        previous_depth,
    );
    let tolerance = max(
        params.settings.y * max(current_distance, 1.0),
        1.0e-3,
    );
    if (distance(world, previous_world) > tolerance) {
        out.color = vec4<f32>(current.rgb, 1.0);
        return out;
    }

    // Neighborhood clamp suppresses ghosting from moving geometry and from
    // reprojection error along edges without needing a velocity buffer.
    var min_color = current.rgb;
    var max_color = current.rgb;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let neighbor = textureLoad(
                current_color,
                clamp_pixel(pixel + vec2<i32>(x, y), size),
                0,
            ).rgb;
            min_color = min(min_color, neighbor);
            max_color = max(max_color, neighbor);
        }
    }

    let history = clamp(
        sample_history(previous_pixel_f),
        min_color,
        max_color,
    );
    let current_weight = clamp(params.settings.z, 0.0, 1.0);
    out.color = vec4<f32>(mix(history, current.rgb, current_weight), 1.0);
    return out;
}
