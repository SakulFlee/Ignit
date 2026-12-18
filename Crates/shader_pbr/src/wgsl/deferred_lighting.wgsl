// Deferred lighting: reconstruct PBR data from the G-buffer, then run the
// same IBL and punctual-light functions used by the forward path.

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<storage> light_store: array<Light>;
@group(0) @binding(2) var diffuse_env_map: texture_cube<f32>;
@group(0) @binding(3) var diffuse_sampler: sampler;
@group(0) @binding(4) var specular_env_map: texture_cube<f32>;
@group(0) @binding(5) var specular_sampler: sampler;
@group(0) @binding(6) var ibl_brdf_lut_texture: texture_2d<f32>;
@group(0) @binding(7) var ibl_brdf_lut_sampler: sampler;

@group(0) @binding(8) var<uniform> shadow_data: ShadowData;
@group(0) @binding(9) var shadow_map_array: texture_depth_2d_array;
@group(0) @binding(10) var shadow_sampler: sampler_comparison;
@group(0) @binding(11) var point_shadow_maps: texture_depth_cube_array;
@group(0) @binding(12) var point_shadow_sampler: sampler_comparison;
@group(0) @binding(13) var<uniform> light_count: u32;

struct PlanarParams {
    /// Each entry is xyz = point on the plane, w = 1 when active.
    planes: array<vec4<f32>, 4>,
    /// Each entry is xyz = plane normal, w = plane tolerance.
    normals: array<vec4<f32>, 4>,
    /// x = roughness fade start, y = fade end, z = reflection intensity.
    fade: vec4<f32>,
    /// Active planar reflector count, capped at 4.
    count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(17) var<uniform> planar_params: PlanarParams;

@group(1) @binding(0) var gbuffer_albedo: texture_2d<f32>;
@group(1) @binding(1) var gbuffer_normal_material: texture_2d<f32>;
@group(1) @binding(2) var gbuffer_emissive: texture_2d<f32>;
@group(1) @binding(3) var depth_texture: texture_depth_2d;
@group(1) @binding(4) var<storage, read> tile_light_counts: array<u32>;
@group(1) @binding(5) var<storage, read> tile_light_indices: array<u32>;
@group(1) @binding(6) var<uniform> tile_params: TileParams;

struct TileParams {
    tiles_x: u32,
    tiles_y: u32,
    max_lights_per_tile: u32,
    tile_size: u32,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct DeferredOutput {
    @location(0) color: vec4<f32>,
    /// The exact environment specular term included in `color`. The
    /// reflection trace subtracts this to replace it with a reflected
    /// radiance, so the cancellation cannot drift from the lighting pass.
    @location(1) environment_specular: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> VertexOutput {
    let uv = vec2<f32>(
        f32((id << 1u) & 2u),
        f32(id & 2u),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    // Keep the unflipped coordinate: it maps directly to NDC for world-space
    // reconstruction, while the G-buffer is read with integer pixel coords.
    out.uv = uv;
    return out;
}

fn deferred_lighting(in: VertexOutput) -> DeferredOutput {
    let pixel = vec2<i32>(in.position.xy);
    let depth = textureLoad(depth_texture, pixel, 0);
    if (depth >= 1.0) {
        discard;
    }

    let albedo_ao = textureLoad(gbuffer_albedo, pixel, 0);
    let normal_material = textureLoad(gbuffer_normal_material, pixel, 0);
    let emissive = textureLoad(gbuffer_emissive, pixel, 0);

    let ndc = vec4<f32>(in.uv * 2.0 - 1.0, depth, 1.0);
    let view_position_h = camera.perspective_projection_invert * ndc;
    let view_position = view_position_h.xyz / view_position_h.w;
    let world_offset = (camera.view_projection_transposed * vec4<f32>(view_position, 0.0)).xyz;
    let world_position = camera.position.xyz + world_offset;

    var pbr: PBRData;
    pbr.albedo = albedo_ao.rgb;
    pbr.alpha = 1.0;
    pbr.N = octahedral_decode(normal_material.xy);
    pbr.roughness = normal_material.z;
    pbr.metallic = normal_material.w;
    pbr.emissive = emissive.rgb;
    pbr.occlusion = albedo_ao.a;
    pbr.V = normalize(camera.position.xyz - world_position);
    pbr.NdotV = clamp(dot(pbr.N, pbr.V), 0.0, 1.0);

    // The planar reflection is sampled at the same pixel for a flat mirror, so
    // pixels on the reflector must use the exact plane normal for the IBL
    // specular. The octahedral G-buffer normal quantizes `(0, 1, 0)` to a
    // slightly tilted normal, which would shift the moon/stars a few pixels
    // away from the planar reflection.
    //
    // The trace blends the IBL out instead of subtracting it, so scale the
    // specular here by the same planar weight the trace will add. That avoids
    // an exact-subtraction residual around bright IBL lights.
    var reflection_normal = pbr.N;
    var planar_weight = 0.0;
    for (var plane_index: u32 = 0u; plane_index < planar_params.count; plane_index = plane_index + 1u) {
        let plane = planar_params.planes[plane_index];
        if (plane.w <= 0.5) {
            continue;
        }
        let normal_data = planar_params.normals[plane_index];
        let plane_normal = normalize(normal_data.xyz);
        let plane_distance = abs(dot(world_position - plane.xyz, plane_normal));
        if (plane_distance <= max(normal_data.w, 0.001)
            && dot(pbr.N, plane_normal) > 0.5) {
            let fade = 1.0 - smoothstep(
                planar_params.fade.x,
                planar_params.fade.y,
                pbr.roughness,
            );
            let weight = clamp(fade * planar_params.fade.z, 0.0, 1.0);
            if (weight > planar_weight) {
                planar_weight = weight;
                reflection_normal = plane_normal;
            }
        }
    }
    let reflection = normalize(reflect(-pbr.V, reflection_normal));
    pbr.ibl_diffuse = textureSample(
        diffuse_env_map,
        diffuse_sampler,
        pbr.N
    ).rgb;

    let specular_mip_count = textureNumLevels(specular_env_map);
    let specular_mip_level = pbr.roughness * pbr.roughness * f32(specular_mip_count - 1u);
    pbr.ibl_specular = sample_environment_specular(
        specular_env_map,
        specular_sampler,
        reflection,
        pbr.roughness,
        specular_mip_level,
    ) * (1.0 - planar_weight);

    pbr.brdf_lut = textureSample(
        ibl_brdf_lut_texture,
        ibl_brdf_lut_sampler,
        vec2<f32>(
            max(pbr.NdotV, 0.0001),
            clamp(pbr.roughness, 0.0001, 1.0)
        )).rg;

    let view_pos = camera.view_projection_matrix * vec4<f32>(world_position, 1.0);
    let view_depth = -view_pos.z;
    let cloud_shadow = cloud_shadow_factor(in.position.xy);

    let tile_size = max(tile_params.tile_size, 1u);
    let tile = vec2<u32>(
        u32(in.position.x) / tile_size,
        u32(in.position.y) / tile_size,
    );
    let tile_index = tile.y * tile_params.tiles_x + tile.x;
    let stored_light_count = tile_light_counts[tile_index];

    var direct_light = vec3(0.0);
    if (stored_light_count == 0xFFFFFFFFu) {
        // The tile had more overlapping lights than fit in the fixed list.
        direct_light = calculate_light_contribution(pbr, world_position, view_depth, cloud_shadow);
    } else {
        let tile_light_count = min(stored_light_count, tile_params.max_lights_per_tile);
        let tile_light_base = tile_index * tile_params.max_lights_per_tile;
        for (var i = 0u; i < tile_light_count; i += 1u) {
            let light_index = tile_light_indices[tile_light_base + i];
            direct_light += calculate_light_index_contribution(
                pbr,
                world_position,
                view_depth,
                light_index,
                cloud_shadow,
            );
        }
    }

    var output = calculate_ambient_ibl(pbr);
    output = max(output, vec3<f32>(0.005));
    output += direct_light;
    output += pbr.emissive;

    let environment_specular = calculate_specular_ibl(pbr)
        * pbr.occlusion
        * AMBIENT_INTENSITY;

    return DeferredOutput(
        vec4<f32>(output, 1.0),
        vec4<f32>(environment_specular, 1.0),
    );
}

@fragment
fn fs_main(in: VertexOutput) -> DeferredOutput {
    return deferred_lighting(in);
}

/// Colour-only variant for frames without reflections: writing a second
/// target would require a full-size environment-specular attachment.
@fragment
fn fs_color_only(in: VertexOutput) -> @location(0) vec4<f32> {
    return deferred_lighting(in).color;
}
