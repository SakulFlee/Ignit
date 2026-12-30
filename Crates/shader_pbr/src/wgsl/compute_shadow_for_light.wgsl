// PBR shading uses the configured PCF kernel; volumetrics use the single-tap
// path because fog is low-frequency and pays for every light in every froxel.
fn compute_shadow_for_light(world_pos: vec3<f32>, view_depth: f32, light_idx: u32, normal: vec3<f32>) -> f32 {
    return compute_shadow_for_light_with_taps(world_pos, view_depth, light_idx, normal, true);
}

fn compute_shadow_for_light_single_tap(world_pos: vec3<f32>, view_depth: f32, light_idx: u32, normal: vec3<f32>) -> f32 {
    return compute_shadow_for_light_with_taps(world_pos, view_depth, light_idx, normal, false);
}

fn sample_shadow_2d_single(
    layer: u32,
    uv: vec2<f32>,
    depth: f32,
    uv_scale: f32,
) -> f32 {
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map_array));
    let max_uv = max(vec2<f32>(uv_scale), 2.0 * texel);
    let clamped_uv = clamp(uv, texel, max_uv - texel);
    return textureSampleCompareLevel(
        shadow_map_array, shadow_sampler, clamped_uv, i32(layer), depth
    );
}

// Returns a negative value when the sample falls outside the cascade.
fn sample_shadow_directional_cascade(
    slot: ShadowSlot,
    biased_world_pos: vec3<f32>,
    bias: f32,
    pcf: bool,
) -> f32 {
    let clip_pos = slot.light_view_proj * vec4<f32>(biased_world_pos, 1.0);
    let ndc = clip_pos.xyz / clip_pos.w;
    let shadow_coord = vec3<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z);
    if (!(all(shadow_coord.xy >= vec2<f32>(0.0))
        && all(shadow_coord.xy < vec2<f32>(1.0))
        && shadow_coord.z >= 0.0
        && shadow_coord.z <= 1.0)) {
        return -1.0;
    }
    if (pcf) {
        return sample_shadow_2d_pcf(
            slot.layer_index,
            shadow_coord.xy * slot.uv_scale,
            shadow_coord.z - bias,
            slot.uv_scale,
        );
    }
    return sample_shadow_2d_single(
        slot.layer_index,
        shadow_coord.xy * slot.uv_scale,
        shadow_coord.z - bias,
        slot.uv_scale,
    );
}

fn sample_point_shadow_pcf(
    layer: u32,
    direction: vec3<f32>,
    depth: f32,
    resolution: f32,
    taps: u32,
) -> f32 {
    if (taps <= 1u) {
        return textureSampleCompareLevel(
            point_shadow_maps, point_shadow_sampler, direction, i32(layer), depth
        );
    }

    let reference_up = select(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.0, 0.0),
        abs(direction.y) > 0.99,
    );
    let right = normalize(cross(reference_up, direction));
    let up = cross(direction, right);
    // A cube face spans 90 degrees, so one face texel is approximately
    // 1 / resolution in tangent direction units.
    let texel_angle = 1.0 / max(resolution, 1.0);

    var sum = 0.0;
    var count = 0u;
    if (taps <= 4u) {
        for (var y = 0; y < 2; y++) {
            for (var x = 0; x < 2; x++) {
                let offset = (vec2<f32>(f32(x), f32(y)) - vec2<f32>(0.5)) * texel_angle;
                let sample_dir = normalize(direction + right * offset.x + up * offset.y);
                sum += textureSampleCompareLevel(
                    point_shadow_maps, point_shadow_sampler,
                    sample_dir, i32(layer), depth
                );
                count += 1u;
            }
        }
    } else if (taps <= 9u) {
        let spacing = 1.5;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let offset = vec2<f32>(f32(x), f32(y)) * spacing * texel_angle;
                let sample_dir = normalize(direction + right * offset.x + up * offset.y);
                sum += textureSampleCompareLevel(
                    point_shadow_maps, point_shadow_sampler,
                    sample_dir, i32(layer), depth
                );
                count += 1u;
            }
        }
    } else {
        let spacing = 1.5;
        for (var y = 0; y < 4; y++) {
            for (var x = 0; x < 4; x++) {
                let offset = (vec2<f32>(f32(x), f32(y)) - vec2<f32>(1.5)) * spacing * texel_angle;
                let sample_dir = normalize(direction + right * offset.x + up * offset.y);
                sum += textureSampleCompareLevel(
                    point_shadow_maps, point_shadow_sampler,
                    sample_dir, i32(layer), depth
                );
                count += 1u;
            }
        }
    }
    return sum / max(f32(count), 1.0);
}

fn pcf_kernel_radius(taps: u32) -> f32 {
    if (taps <= 1u) {
        return 0.0;
    }
    if (taps <= 4u) {
        return 1.5;
    }
    if (taps <= 9u) {
        return 2.5;
    }
    return 3.5;
}

fn shadow_world_bias(
    slot_bias: f32,
    n_dot_l: f32,
    resolution_scale: f32,
    world_texel: f32,
    pcf: bool,
    kernel_radius: f32,
) -> f32 {
    let legacy =
        slot_bias * max(1.0 - clamp(n_dot_l, 0.0, 1.0), 0.01) * 2.0 * resolution_scale;
    if (!pcf || kernel_radius <= 0.0) {
        return legacy;
    }

    // Offset the receiver toward the light so every PCF tap compares against
    // the surface behind the receiver plane instead of the receiver itself.
    // The depth change across the kernel grows with the surface slope.
    let cos_light = clamp(n_dot_l, 0.0, 1.0);
    let slope = sqrt(max(1.0 - cos_light * cos_light, 0.0)) / max(cos_light, 0.15);
    let pcf_offset = world_texel * kernel_radius * (0.1 + min(slope, 6.0)) * 1.25;
    return max(legacy, pcf_offset);
}

fn compute_shadow_for_light_with_taps(
    world_pos: vec3<f32>,
    view_depth: f32,
    light_idx: u32,
    normal: vec3<f32>,
    pcf: bool,
) -> f32 {
    var factor = 1.0;
    let light = light_store[light_idx];

    var to_light: vec3<f32>;
    if (light.direction.w == LIGHT_TYPE_DIRECTIONAL) {
        to_light = normalize(-light.direction.xyz);
    } else {
        to_light = normalize(light.position.xyz - world_pos);
    }
    let n_dot_l = dot(normal, to_light);

    if (light_idx >= MAX_SHADOW_LIGHTS) {
        return 1.0;
    }

    let taps = shadow_data.header.y;
    let kernel_radius = pcf_kernel_radius(taps);
    let word = light_idx / 4u;
    let lane = light_idx % 4u;
    let first = shadow_data.first_slot[word][lane];
    let count = shadow_data.slot_count[word][lane];
    for (var offset = 0u; offset < count; offset++) {
        let slot = shadow_data.slots[first + offset];

        // A smaller shadow map covers more world space per texel, so the same
        // bias produces more self-shadowing. Scale it against the physical
        // array resolution to preserve the 2048 behaviour at lower sizes.
        let resolution_scale = max(
            1.0,
            f32(textureDimensions(shadow_map_array).x) / max(f32(slot.resolution), 1.0),
        );
        let bias = slope_scaled_bias(slot.bias, n_dot_l) * resolution_scale;

        if (slot.shadow_type == SHADOW_TYPE_DIRECTIONAL_CASCADE) {
            if (view_depth > slot.cascade_split_depth) {
                continue;
            }
            let world_bias = shadow_world_bias(
                slot.bias,
                n_dot_l,
                resolution_scale,
                slot.texel_world_scale,
                pcf,
                kernel_radius,
            );
            let biased_world_pos = world_pos + to_light * world_bias;
            let current = sample_shadow_directional_cascade(
                slot, biased_world_pos, bias, pcf
            );
            if (current >= 0.0) {
                factor = current;
                if (pcf
                    && view_depth > slot.cascade_blend_start
                    && offset + 1u < count) {
                    let next = shadow_data.slots[first + offset + 1u];
                    if (next.shadow_type == SHADOW_TYPE_DIRECTIONAL_CASCADE) {
                        let next_resolution_scale = max(
                            1.0,
                            f32(textureDimensions(shadow_map_array).x)
                                / max(f32(next.resolution), 1.0),
                        );
                        let next_bias =
                            slope_scaled_bias(next.bias, n_dot_l) * next_resolution_scale;
                        let next_world_bias = shadow_world_bias(
                            next.bias,
                            n_dot_l,
                            next_resolution_scale,
                            next.texel_world_scale,
                            pcf,
                            kernel_radius,
                        );
                        let next_factor = sample_shadow_directional_cascade(
                            next,
                            world_pos + to_light * next_world_bias,
                            next_bias,
                            true,
                        );
                        if (next_factor >= 0.0) {
                            let weight = smoothstep(
                                slot.cascade_blend_start,
                                slot.cascade_split_depth,
                                view_depth,
                            );
                            factor = mix(current, next_factor, weight);
                        }
                    }
                }
                return factor;
            }
        } else if (slot.shadow_type == SHADOW_TYPE_SPOT) {
            let dist = length(light.position.xyz - world_pos);
            if (dist > slot.cascade_split_depth) {
                continue;
            }

            let bias_scale = clamp(SPOT_BIAS_SCALE / max(dist * dist, 0.1), 0.5, 5.0);
            let world_bias = shadow_world_bias(
                slot.bias,
                n_dot_l,
                resolution_scale,
                dist * slot.texel_world_scale,
                pcf,
                kernel_radius,
            );
            let biased_world_pos = world_pos + to_light * world_bias;
            let clip_pos = slot.light_view_proj * vec4<f32>(biased_world_pos, 1.0);

            if (clip_pos.w <= 0.001) {
                return 1.0;
            }
            let ndc = clip_pos.xyz / clip_pos.w;
            let shadow_coord = vec3<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z);
            if (all(shadow_coord.xy >= vec2<f32>(0.0)) && all(shadow_coord.xy < vec2<f32>(1.0)) && shadow_coord.z >= 0.0 && shadow_coord.z <= 1.0) {
                if (pcf) {
                    factor = sample_shadow_2d_pcf(
                        slot.layer_index,
                        shadow_coord.xy * slot.uv_scale,
                        shadow_coord.z - bias * bias_scale,
                        slot.uv_scale,
                    );
                } else {
                    factor = sample_shadow_2d_single(
                        slot.layer_index,
                        shadow_coord.xy * slot.uv_scale,
                        shadow_coord.z - bias * bias_scale,
                        slot.uv_scale,
                    );
                }
                return factor;
            }
            continue;
        } else if (slot.shadow_type == SHADOW_TYPE_POINT) {
            let light_pos = slot.light_view_proj[3].xyz;
            let light_dist = length(light_pos - world_pos);
            let world_bias = shadow_world_bias(
                slot.bias,
                n_dot_l,
                resolution_scale,
                light_dist * slot.texel_world_scale,
                pcf,
                kernel_radius,
            );
            let biased_world_pos = world_pos + to_light * world_bias;
            let frag_to_light = biased_world_pos - light_pos;
            let direction = normalize(frag_to_light);
            let abs_vec = abs(frag_to_light);
            let view_z = max(max(abs_vec.x, abs_vec.y), abs_vec.z);
            let far_plane = slot.cascade_split_depth;
            let near_plane = slot.near_plane;

            let depth = far_plane / (far_plane - near_plane) - far_plane * near_plane / (view_z * (far_plane - near_plane));

            if (pcf) {
                factor = sample_point_shadow_pcf(
                    slot.layer_index,
                    direction,
                    depth - bias,
                    f32(slot.resolution),
                    taps,
                );
            } else {
                factor = textureSampleCompareLevel(
                    point_shadow_maps, point_shadow_sampler,
                    direction, i32(slot.layer_index), depth - bias
                );
            }
            return factor;
        }
    }
    return 1.0;
}
