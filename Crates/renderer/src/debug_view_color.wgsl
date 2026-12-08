// Colour render-stage debug view.
//
// Used for scene colour, G-buffer targets, bloom/glare mips, TAA output, and
// SMAA intermediates. The vertex stage carries UVs so the same pipeline works
// for a fullscreen view and for a viewport-scoped atlas tile.

struct DebugParams {
    exposure: f32,
    channel: u32,
    slice: u32,
    crop: f32,
    tile_aspect: f32,
    mode: u32,
    _pad: vec2<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: DebugParams;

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
    // Source textures are sampled with V down, matching framebuffer
    // coordinates, so flip the clip-space Y axis here.
    out.uv = vec2<f32>(0.5 + 0.5 * clip.x, 0.5 - 0.5 * clip.y);
    return out;
}

fn octahedral_decode(encoded: vec2<f32>) -> vec3<f32> {
    let value = encoded * 2.0 - vec2<f32>(1.0);
    var normal = vec3<f32>(value.x, value.y, 1.0 - abs(value.x) - abs(value.y));
    if (normal.z < 0.0) {
        normal = vec3<f32>(
            (1.0 - abs(normal.y)) * select(-1.0, 1.0, normal.x >= 0.0),
            (1.0 - abs(normal.x)) * select(-1.0, 1.0, normal.y >= 0.0),
            normal.z,
        );
    }
    return normalize(normal);
}

fn isolate(value: vec4<f32>, channel: u32) -> vec3<f32> {
    if (channel == 1u) {
        return vec3<f32>(value.r);
    }
    if (channel == 2u) {
        return vec3<f32>(value.g);
    }
    if (channel == 3u) {
        return vec3<f32>(value.b);
    }
    if (channel == 4u) {
        return vec3<f32>(value.a);
    }
    return value.rgb;
}

/// Scales UVs to preserve the source aspect inside the tile.
fn fit_aspect(uv: vec2<f32>, source_aspect: f32) -> vec2<f32> {
    var scale = vec2<f32>(1.0, 1.0);
    if (source_aspect > params.tile_aspect) {
        scale.y = params.tile_aspect / source_aspect;
    } else {
        scale.x = source_aspect / params.tile_aspect;
    }
    return (uv - vec2<f32>(0.5)) * scale + vec2<f32>(0.5);
}

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    let dimensions = vec2<f32>(textureDimensions(source));
    var uv = in.uv * params.crop;

    if (params.tile_aspect > 0.0) {
        uv = fit_aspect(uv, dimensions.x / max(dimensions.y, 1.0));
        if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }

    let coordinate = vec2<i32>(
        clamp(uv * dimensions, vec2<f32>(0.0), dimensions - vec2<f32>(1.0)),
    );
    var value = textureLoad(source, coordinate, 0);

    if (params.mode == 1u) {
        // Target 1 packs the octahedral normal in RG, roughness in B, and
        // metallic in A.
        let normal = octahedral_decode(value.rg);
        value = vec4<f32>(normal * 0.5 + vec3<f32>(0.5), value.a);
    } else if (params.mode == 2u) {
        // Present roughness and metallic as separable luminance channels.
        value = vec4<f32>(value.b, value.a, 0.0, 1.0);
    } else if (params.exposure > 0.0) {
        value = vec4<f32>(1.0 - exp(-value.rgb * params.exposure), 1.0);
    }

    return vec4<f32>(isolate(value, params.channel), 1.0);
}
