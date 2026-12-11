struct DebugParams {
    target_size: vec2<f32>,
    mode: f32,
    _padding: f32,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: DebugParams;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let dimensions = vec2<f32>(textureDimensions(source));
    let uv = position.xy / params.target_size;
    let coordinate = vec2<i32>(
        clamp(uv * dimensions, vec2<f32>(0.0), dimensions - vec2<f32>(1.0)),
    );
    let value = textureLoad(source, coordinate, 0);
    if (params.mode > 2.5) {
        // Signed reflection delta: neutral grey at zero, darker for negative
        // deltas (the IBL term being removed) and brighter for positive ones.
        return vec4<f32>(
            clamp(vec3<f32>(0.5) + value.rgb * 4.0, vec3<f32>(0.0), vec3<f32>(1.0)),
            1.0,
        );
    }
    if (params.mode > 1.5) {
        // Tonemap HDR reflection targets so dark reflected geometry is still
        // readable instead of clipping the bright moon to white.
        let mapped = value.rgb / (vec3<f32>(1.0) + max(value.rgb, vec3<f32>(0.0)));
        return vec4<f32>(mapped, 1.0);
    }
    if (params.mode > 0.5) {
        // Show a channel as grayscale. Screen-space reflections use alpha for
        // the reflection coverage weight.
        return vec4<f32>(vec3<f32>(value.a), 1.0);
    }
    return vec4<f32>(value.rgb, 1.0);
}
