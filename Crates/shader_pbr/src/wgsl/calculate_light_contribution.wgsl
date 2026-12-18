fn calculate_light_index_contribution(
    pbr: PBRData,
    world_position: vec3<f32>,
    view_depth: f32,
    light_index: u32,
    cloud_shadow: f32,
) -> vec3<f32> {
    if (light_index >= light_count) {
        return vec3(0.0);
    }

    let light = light_store[light_index];
    if (light.color.w == 0.0) {
        return vec3(0.0);
    }
    if (light.params.z > 0.0) {
        let dist_sq = dot(light.position.xyz - world_position, light.position.xyz - world_position);
        if (dist_sq > light.params.z) {
            return vec3(0.0);
        }
    }

    let contrib = calculate_light_brdf(light, pbr, world_position);
    if (contrib.ndotl <= 0.0) {
        return vec3(0.0);
    }

    let shadow = compute_shadow_for_light(world_position, view_depth, light_index, pbr.N);
    // Cloud shadows attenuate the sun (directional lights) only. Point, spot
    // and ambient lighting stay unchanged underneath an overcast deck.
    let cloud = select(1.0, cloud_shadow, light.direction.w == LIGHT_TYPE_DIRECTIONAL);
    return contrib.brdf * shadow * cloud;
}

fn calculate_light_contribution(
    pbr: PBRData,
    world_position: vec3<f32>,
    view_depth: f32,
    cloud_shadow: f32,
) -> vec3<f32> {
    var Lo = vec3(0.0);
    for (var i = u32(0); i < light_count; i++) {
        Lo += calculate_light_index_contribution(pbr, world_position, view_depth, i, cloud_shadow);
    }
    return Lo;
}
