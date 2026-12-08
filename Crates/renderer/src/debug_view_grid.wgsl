// Tiled light-culling debug view.
//
// Renders each screen tile as a heat map of the lights that overlap it, so the
// light grid can be inspected without a dedicated readback path.

struct GridParams {
    tiles_x: u32,
    tiles_y: u32,
    max_lights: u32,
    _pad: u32,
}

@group(0) @binding(0) var<storage, read> counts: array<u32>;
@group(0) @binding(1) var<uniform> params: GridParams;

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
    let tiles_x = max(params.tiles_x, 1u);
    let tiles_y = max(params.tiles_y, 1u);
    let tiles = vec2<f32>(f32(tiles_x), f32(tiles_y));
    let tile = vec2<u32>(
        min(vec2<u32>(floor(in.uv * tiles)), vec2<u32>(tiles_x - 1u, tiles_y - 1u)),
    );
    let count = counts[tile.y * tiles_x + tile.x];

    // 0xFFFFFFFF marks a tile that overflowed its fixed light list and falls
    // back to the full light loop. Show it as red so it is not mistaken for a
    // cool tile.
    if (count == 0xFFFFFFFFu) {
        return vec4<f32>(0.9, 0.15, 0.1, 1.0);
    }

    let t = clamp(f32(count) / max(f32(params.max_lights), 1.0), 0.0, 1.0);
    let heat = sqrt(t);
    let color = mix(vec3<f32>(0.02, 0.05, 0.16), vec3<f32>(1.0, 0.85, 0.2), heat);
    return vec4<f32>(color, 1.0);
}
