fn sample_shadow_2d_pcf(
    layer: u32,
    uv: vec2<f32>,
    depth: f32,
    uv_scale: f32,
) -> f32 {
    // The layer is allocated at the full array size; `uv_scale` maps the full
    // light frustum into the smaller viewport it was rasterized at. Taps still
    // step by one physical array texel.
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map_array));
    let max_uv = max(vec2<f32>(uv_scale), 2.0 * texel);
    let min_uv = texel;
    let max_sample_uv = max_uv - texel;
    let clamped_uv = clamp(uv, min_uv, max_sample_uv);
    let taps = shadow_data.header.y;

    if (taps <= 1u) {
        return textureSampleCompareLevel(
            shadow_map_array, shadow_sampler, clamped_uv, i32(layer), depth
        );
    }

    // The kernels are deterministic (no per-pixel rotation) so they stay
    // stable under the default spatial AA modes. The comparison sampler's
    // bilinear filtering already covers a 2x2 texel footprint per tap, so
    // spacing the taps slightly wider smooths the edge without speckle.
    var sum = 0.0;
    var count = 0u;

    if (taps <= 4u) {
        for (var y = 0; y < 2; y++) {
            for (var x = 0; x < 2; x++) {
                let offset = (vec2<f32>(f32(x), f32(y)) - vec2<f32>(0.5)) * texel;
                sum += textureSampleCompareLevel(
                    shadow_map_array,
                    shadow_sampler,
                    clamp(clamped_uv + offset, min_uv, max_sample_uv),
                    i32(layer),
                    depth,
                );
                count += 1u;
            }
        }
    } else if (taps <= 9u) {
        let spacing = 1.5;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let offset = vec2<f32>(f32(x), f32(y)) * spacing * texel;
                sum += textureSampleCompareLevel(
                    shadow_map_array,
                    shadow_sampler,
                    clamp(clamped_uv + offset, min_uv, max_sample_uv),
                    i32(layer),
                    depth,
                );
                count += 1u;
            }
        }
    } else {
        // 4x4 grid spaced wider than the 9-tap kernel for softer, smoother
        // edges on large spot-light texels.
        let spacing = 1.5;
        for (var y = 0; y < 4; y++) {
            for (var x = 0; x < 4; x++) {
                let offset = (vec2<f32>(f32(x), f32(y)) - vec2<f32>(1.5)) * spacing * texel;
                sum += textureSampleCompareLevel(
                    shadow_map_array,
                    shadow_sampler,
                    clamp(clamped_uv + offset, min_uv, max_sample_uv),
                    i32(layer),
                    depth,
                );
                count += 1u;
            }
        }
    }

    return sum / max(f32(count), 1.0);
}
