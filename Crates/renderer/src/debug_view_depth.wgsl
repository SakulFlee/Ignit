// Depth render-stage debug view.
//
// Samples a depth attachment and maps the visible range to a near-bright ramp.
// A compute pre-pass estimates the range so a distant-heavy scene does not
// render as a flat grey square.

struct DebugParams {
    exposure: f32,
    channels: u32,
    slice: u32,
    crop: f32,
    tile_aspect: f32,
    mode: u32,
    source_aspect: f32,
    _pad: f32,
}

struct DepthRange {
    min_depth: u32,
    max_depth: u32,
    smoothed_min: u32,
    smoothed_max: u32,
}

@group(0) @binding(0) var source: texture_depth_2d;
@group(0) @binding(1) var<uniform> params: DebugParams;
@group(0) @binding(2) var<storage, read> range: DepthRange;

struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> FragmentInput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let clip = positions[index];
    var out: FragmentInput;
    out.position = vec4<f32>(clip, 0.0, 1.0);
    out.uv = vec2<f32>(0.5 + 0.5 * clip.x, 0.5 - 0.5 * clip.y);
    return out;
}

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    let dimensions = vec2<f32>(textureDimensions(source));
    var uv = in.uv * params.crop;

    if (params.tile_aspect > 0.0) {
        let source_aspect = select(
            dimensions.x / max(dimensions.y, 1.0),
            params.source_aspect,
            params.source_aspect > 0.0,
        );
        var scale = vec2<f32>(1.0, 1.0);
        if (source_aspect > params.tile_aspect) {
            scale.y = params.tile_aspect / source_aspect;
        } else {
            scale.x = source_aspect / params.tile_aspect;
        }
        uv = (uv - vec2<f32>(0.5)) * scale + vec2<f32>(0.5);
        if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }

    let coordinate = vec2<i32>(
        clamp(uv * dimensions, vec2<f32>(0.0), dimensions - vec2<f32>(1.0)),
    );
    let depth = textureLoad(source, coordinate, 0);

    // Invert so near geometry is bright and the far plane is black. When the
    // range pass found visible geometry, stretch the scene's actual depth range
    // across the full ramp instead of drawing everything as near-uniform grey.
    var value = 1.0 - depth;
    if (range.smoothed_max > range.smoothed_min) {
        let min_depth = bitcast<f32>(range.smoothed_min);
        let max_depth = bitcast<f32>(range.smoothed_max);
        let span = max(max_depth - min_depth, 1e-6);
        value = clamp(1.0 - (depth - min_depth) / span, 0.0, 1.0);
    }

    return vec4<f32>(value, value, value, 1.0);
}
