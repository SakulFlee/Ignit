// Colour render-stage debug view.
//
// Used for scene colour, G-buffer targets, bloom/glare mips, TAA output, and
// SMAA intermediates. The vertex stage carries UVs so the same pipeline works
// for a fullscreen view and for a viewport-scoped atlas tile.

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

/// Builds the output colour from the selected channels.
///
/// RGB channels keep their own colour. Alpha is added as luminance so it stays
/// visible both alone and combined with RGB.
fn mask_channels(value: vec4<f32>, channels: u32) -> vec3<f32> {
    var color = vec3<f32>(0.0, 0.0, 0.0);
    if (channels & 1u) != 0u {
        color.x = value.r;
    }
    if (channels & 2u) != 0u {
        color.y = value.g;
    }
    if (channels & 4u) != 0u {
        color.z = value.b;
    }
    if (channels & 8u) != 0u {
        color += vec3<f32>(value.a);
    }
    return min(color, vec3<f32>(1.0));
}

/// Scales UVs to preserve the source's display aspect inside the tile.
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
        let source_aspect = select(
            dimensions.x / max(dimensions.y, 1.0),
            params.source_aspect,
            params.source_aspect > 0.0,
        );
        uv = fit_aspect(uv, source_aspect);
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
    } else if (params.mode == 3u) {
        // Signed reflection delta: neutral grey at zero, darker for negative
        // deltas (the IBL term being removed) and brighter for positive ones.
        value = vec4<f32>(
            clamp(vec3<f32>(0.5) + value.rgb * 4.0, vec3<f32>(0.0), vec3<f32>(1.0)),
            1.0,
        );
    } else if (params.mode == 4u) {
        // Reflection coverage stores the weight in alpha.
        value = vec4<f32>(vec3<f32>(value.a), 1.0);
    } else if (params.exposure > 0.0) {
        value = vec4<f32>(1.0 - exp(-value.rgb * params.exposure), 1.0);
    }

    return vec4<f32>(mask_channels(value, params.channels), 1.0);
}
