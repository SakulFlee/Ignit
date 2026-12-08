// Volumetric froxel debug view.
//
// Shows one depth slice of the 3D in-scattering grid. The slice is indexed
// along view distance, so lower indices are closer to the camera.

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

@group(0) @binding(0) var source: texture_3d<f32>;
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
    out.uv = vec2<f32>(0.5 + 0.5 * clip.x, 0.5 - 0.5 * clip.y);
    return out;
}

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

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    let dimensions = vec3<f32>(textureDimensions(source));
    var uv = in.uv;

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

    let xy = vec2<i32>(
        clamp(uv * dimensions.xy, vec2<f32>(0.0), dimensions.xy - vec2<f32>(1.0)),
    );
    let slice = min(params.slice, u32(max(dimensions.z, 1.0)) - 1u);
    var value = textureLoad(source, vec3<i32>(xy, i32(slice)), 0);

    if (params.exposure > 0.0) {
        value = vec4<f32>(1.0 - exp(-value.rgb * params.exposure), 1.0);
    }

    return vec4<f32>(mask_channels(value, params.channels), 1.0);
}
