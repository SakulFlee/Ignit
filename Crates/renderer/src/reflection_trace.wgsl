// Screen-space reflection trace.
//
// Runs at full resolution. One mirror ray is marched in world space and tested
// against the deferred depth buffer; hits replace the specular IBL term with
// the radiance already rendered at the hit pixel. The output is the reflection
// delta in RGB and the coverage weight in alpha, composited at full resolution
// by `reflection_composite.wgsl`.
//
// Only deferred opaque pixels participate: `gbuffer_emissive.a` stores the
// deferred camera distance (zero on the cleared sky). Pixels overwritten by
// later forward opaque draws have a different final depth distance and are
// rejected before tracing.

struct ReflectionParams {
    full_size: vec2<f32>,
    trace_size: vec2<f32>,
    near: f32,
    far: f32,
    is_perspective: f32,
    max_distance: f32,
    thickness: f32,
    roughness_fade_start: f32,
    roughness_fade_end: f32,
    intensity: f32,
    max_steps: u32,
    refine_steps: u32,
    glare_enabled: u32,
    planar_glare_enabled: u32,
    planar_count: u32,
    backface_stride: u32,
    _planar_pad1: u32,
    _planar_pad2: u32,
    planar_planes: array<vec4<f32>, 4>,
    planar_normals: array<vec4<f32>, 4>,
}

// Subset of the world bind group. The pipeline layout is the full world layout;
// unused entries do not need a shader declaration.
@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(4) var specular_env_map: texture_cube<f32>;
@group(0) @binding(5) var specular_sampler: sampler;
@group(0) @binding(6) var ibl_brdf_lut_texture: texture_2d<f32>;
@group(0) @binding(7) var ibl_brdf_lut_sampler: sampler;

@group(1) @binding(0) var scene_color_texture: texture_2d<f32>;
@group(1) @binding(1) var depth_texture: texture_depth_2d;
@group(1) @binding(2) var gbuffer_albedo: texture_2d<f32>;
@group(1) @binding(3) var gbuffer_normal_material: texture_2d<f32>;
@group(1) @binding(4) var gbuffer_emissive: texture_2d<f32>;
@group(1) @binding(5) var<uniform> params: ReflectionParams;
@group(1) @binding(6) var planar_texture: texture_2d_array<f32>;
@group(1) @binding(7) var environment_specular_texture: texture_2d<f32>;
@group(1) @binding(8) var glare_texture: texture_2d<f32>;
@group(1) @binding(9) var planar_glare_texture: texture_2d_array<f32>;
@group(1) @binding(10) var reflection_probe_texture: texture_2d_array<f32>;
@group(1) @binding(11) var reflection_probe_sampler: sampler;
@group(1) @binding(12) var<storage, read> backface_depths: array<f32>;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

struct RaySample {
    valid: bool,
    hit: bool,
    /// The sample landed on the far plane, so the ray sees the skybox.
    sky: bool,
    uv: vec2<f32>,
    ray_depth: f32,
    surface_depth: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> VertexOutput {
    let uv = vec2<f32>(
        f32((id << 1u) & 2u),
        f32(id & 2u),
    );

    var out: VertexOutput;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

/// View-space distance for a non-linear depth-buffer value.
fn linearize_depth(z: f32) -> f32 {
    if (params.is_perspective > 0.5) {
        let denominator = max(params.far - z * (params.far - params.near), 1.0e-6);
        return (params.near * params.far) / denominator;
    }
    return params.near + z * (params.far - params.near);
}

fn pixel_from_uv(uv: vec2<f32>) -> vec2<i32> {
    let size = vec2<i32>(params.full_size);
    return clamp(vec2<i32>(uv * params.full_size), vec2<i32>(0), size - vec2<i32>(1));
}

fn load_scene_color(pixel: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(params.full_size);
    let coordinate = clamp(pixel, vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(scene_color_texture, coordinate, 0);
}

fn sample_scene_color(uv: vec2<f32>) -> vec3<f32> {
    let coordinate = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * params.full_size
        - vec2<f32>(0.5);
    let base = vec2<i32>(floor(coordinate));
    let fraction = fract(coordinate);
    let c00 = load_scene_color(base);
    let c10 = load_scene_color(base + vec2<i32>(1, 0));
    let c01 = load_scene_color(base + vec2<i32>(0, 1));
    let c11 = load_scene_color(base + vec2<i32>(1, 1));
    return mix(
        mix(c00, c10, fraction.x),
        mix(c01, c11, fraction.x),
        fraction.y,
    ).rgb;
}

/// Bilinear lookup of the half-resolution screen-space light glare target.
fn sample_glare(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(glare_texture));
    let coordinate = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(size)
        - vec2<f32>(0.5);
    let base = vec2<i32>(floor(coordinate));
    let fraction = fract(coordinate);
    let max_pixel = size - vec2<i32>(1);
    let c00 = textureLoad(glare_texture, clamp(base, vec2<i32>(0), max_pixel), 0).rgb;
    let c10 = textureLoad(
        glare_texture,
        clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_pixel),
        0,
    ).rgb;
    let c01 = textureLoad(
        glare_texture,
        clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_pixel),
        0,
    ).rgb;
    let c11 = textureLoad(
        glare_texture,
        clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_pixel),
        0,
    ).rgb;
    return mix(
        mix(c00, c10, fraction.x),
        mix(c01, c11, fraction.x),
        fraction.y,
    );
}

/// Samples the glare target rendered from one mirrored planar camera. The
/// planar view uses the same horizontal flip as `planar_texture`.
fn sample_planar_glare(pixel: vec2<i32>, layer: u32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) / params.full_size;
    return sample_planar_glare_texture(vec2<f32>(1.0 - uv.x, uv.y), layer);
}

fn sample_planar_glare_texture(uv: vec2<f32>, layer: u32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(planar_glare_texture));
    let coordinate = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(size)
        - vec2<f32>(0.5);
    let base = vec2<i32>(floor(coordinate));
    let fraction = fract(coordinate);
    let max_pixel = size - vec2<i32>(1);
    let c00 = textureLoad(
        planar_glare_texture,
        clamp(base, vec2<i32>(0), max_pixel),
        i32(layer),
        0,
    ).rgb;
    let c10 = textureLoad(
        planar_glare_texture,
        clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_pixel),
        i32(layer),
        0,
    ).rgb;
    let c01 = textureLoad(
        planar_glare_texture,
        clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_pixel),
        i32(layer),
        0,
    ).rgb;
    let c11 = textureLoad(
        planar_glare_texture,
        clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_pixel),
        i32(layer),
        0,
    ).rgb;
    return mix(
        mix(c00, c10, fraction.x),
        mix(c01, c11, fraction.x),
        fraction.y,
    );
}

/// Samples the six-layer scene reflection probe using the same proper face
/// orientations its cameras were rendered with.
///
/// Mip selection uses explicit derivatives derived from the continuous world
/// reflection direction rather than the piecewise face UVs, so face seams do
/// not produce huge implicit derivatives or blur spikes.
fn sample_reflection_probe(direction: vec3<f32>) -> vec3<f32> {
    let d = normalize(direction);
    let ad = abs(d);
    var layer = 4;
    var face_forward = vec3<f32>(0.0, 0.0, 1.0);
    var face_right = vec3<f32>(-1.0, 0.0, 0.0);
    var face_up = vec3<f32>(0.0, 1.0, 0.0);
    if (ad.x >= ad.y && ad.x >= ad.z) {
        if (d.x >= 0.0) {
            layer = 0;
            face_forward = vec3<f32>(1.0, 0.0, 0.0);
            face_right = vec3<f32>(0.0, 0.0, 1.0);
            face_up = vec3<f32>(0.0, 1.0, 0.0);
        } else {
            layer = 1;
            face_forward = vec3<f32>(-1.0, 0.0, 0.0);
            face_right = vec3<f32>(0.0, 0.0, -1.0);
            face_up = vec3<f32>(0.0, 1.0, 0.0);
        }
    } else if (ad.y >= ad.z) {
        if (d.y >= 0.0) {
            layer = 2;
            face_forward = vec3<f32>(0.0, 1.0, 0.0);
            face_right = vec3<f32>(1.0, 0.0, 0.0);
            face_up = vec3<f32>(0.0, 0.0, 1.0);
        } else {
            layer = 3;
            face_forward = vec3<f32>(0.0, -1.0, 0.0);
            face_right = vec3<f32>(-1.0, 0.0, 0.0);
            face_up = vec3<f32>(0.0, 0.0, 1.0);
        }
    } else if (d.z < 0.0) {
        layer = 5;
        face_forward = vec3<f32>(0.0, 0.0, -1.0);
        face_right = vec3<f32>(1.0, 0.0, 0.0);
        face_up = vec3<f32>(0.0, 1.0, 0.0);
    } else {
        layer = 4;
        face_forward = vec3<f32>(0.0, 0.0, 1.0);
        face_right = vec3<f32>(-1.0, 0.0, 0.0);
        face_up = vec3<f32>(0.0, 1.0, 0.0);
    }

    let depth = max(dot(d, face_forward), 1.0e-6);
    let projected = vec2<f32>(dot(d, face_right), dot(d, face_up));
    let ndc = projected / depth;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);

    let dd_dx = dpdx(direction);
    let dd_dy = dpdy(direction);
    let projected_dx = vec2<f32>(dot(dd_dx, face_right), dot(dd_dx, face_up));
    let projected_dy = vec2<f32>(dot(dd_dy, face_right), dot(dd_dy, face_up));
    let depth_dx = dot(dd_dx, face_forward);
    let depth_dy = dot(dd_dy, face_forward);
    let ndc_dx = (projected_dx * depth - projected * depth_dx) / (depth * depth);
    let ndc_dy = (projected_dy * depth - projected * depth_dy) / (depth * depth);
    let uv_dx = vec2<f32>(ndc_dx.x * 0.5, -ndc_dx.y * 0.5);
    let uv_dy = vec2<f32>(ndc_dy.x * 0.5, -ndc_dy.y * 0.5);
    let face_size = f32(textureDimensions(reflection_probe_texture).x);
    let footprint = max(length(uv_dx), length(uv_dy)) * face_size;
    let max_level = f32(textureNumLevels(reflection_probe_texture) - 1u);
    let level = clamp(log2(max(footprint, 1.0)), 0.0, max_level);
    return textureSampleLevel(
        reflection_probe_texture,
        reflection_probe_sampler,
        uv,
        i32(layer),
        level,
    ).rgb;
}

fn world_position_from(pixel: vec2<i32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) / params.full_size;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let view_position_h = camera.perspective_projection_invert * vec4<f32>(ndc, depth, 1.0);
    let view_position = view_position_h.xyz / view_position_h.w;
    let world_offset = (camera.view_projection_transposed * vec4<f32>(view_position, 0.0)).xyz;
    return camera.position.xyz + world_offset;
}

/// Samples the mirrored offscreen view for a reflector pixel.
///
/// The planar pass renders with a horizontally flipped projection so mirrored
/// camera winding stays consistent with the material cull mode; undo that flip.
fn load_planar(pixel: vec2<i32>, layer: u32) -> vec3<f32> {
    let size = vec2<i32>(params.full_size);
    let coordinate = vec2<i32>(size.x - 1 - pixel.x, pixel.y);
    return textureLoad(
        planar_texture,
        clamp(coordinate, vec2<i32>(0), size - vec2<i32>(1)),
        i32(layer),
        0,
    ).rgb;
}

/// Projects one marched point and compares it with the depth buffer.
fn trace_point(position: vec3<f32>) -> RaySample {
    var out: RaySample;
    out.valid = false;
    out.hit = false;
    out.sky = false;
    out.uv = vec2<f32>(0.0);
    out.ray_depth = 0.0;
    out.surface_depth = 0.0;

    let clip = camera.perspective_view_projection_matrix * vec4<f32>(position, 1.0);
    if (clip.w <= 0.0) {
        return out;
    }

    let ndc = clip.xyz / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return out;
    }
    out.valid = true;
    out.uv = uv;

    let ray_depth = select(
        linearize_depth(ndc.z),
        clip.w,
        params.is_perspective > 0.5,
    );
    out.ray_depth = ray_depth;

    let pixel = pixel_from_uv(uv);
    let sampled = textureLoad(depth_texture, pixel, 0);
    if (sampled >= 1.0) {
        // The pixel is the sky. The main loop can use the rendered skybox from
        // scene color instead of the blurred environment cubemap.
        out.sky = true;
        return out;
    }

    let surface_depth = linearize_depth(sampled);
    out.surface_depth = surface_depth;
    // Closed deferred geometry writes its back faces into a separate depth
    // buffer. When one exists at this pixel, the visible surface occupies the
    // interval from the front depth to the back-face depth, so a ray point is
    // inside the object whenever its depth falls within that interval. This
    // catches reflections of foreground objects on their far side without
    // latching onto rays that pass completely behind a nearby silhouette.
    // Single-sided geometry has no back-face sample and keeps the bounded
    // surface-thickness shell.
    let backface_index = u32(pixel.y) * params.backface_stride + u32(pixel.x);
    let backface_sample = select(1.0, backface_depths[backface_index], backface_index < arrayLength(&backface_depths));
    let backface_depth = linearize_depth(backface_sample);
    let has_backface = backface_sample < 1.0
        && backface_depth > surface_depth + 1.0e-4;
    let depth_limit = select(
        surface_depth + params.thickness,
        backface_depth,
        has_backface,
    );
    out.hit = ray_depth > surface_depth + 1.0e-4
        && ray_depth <= depth_limit + 1.0e-4;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let trace_uv = in.position.xy / params.trace_size;
    let pixel = pixel_from_uv(trace_uv);
    let depth = textureLoad(depth_texture, pixel, 0);
    if (depth >= 1.0) {
        return vec4<f32>(0.0);
    }
    let surface_position = world_position_from(pixel, depth);

    // Deferred coverage: G-buffer emissive alpha stores the deferred camera
    // distance (zero on the cleared sky). Forward opaque models draw after the
    // deferred lighting pass and overwrite scene depth without touching the
    // G-buffer, so the G-buffer behind them can still contain a valid deferred
    // surface. Reject any pixel whose final scene depth no longer matches the
    // deferred surface it was shaded from.
    let gbuffer_emissive_value = textureLoad(gbuffer_emissive, pixel, 0);
    if (gbuffer_emissive_value.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let deferred_distance = gbuffer_emissive_value.a;
    let surface_distance = length(surface_position - camera.position.xyz);
    if (abs(surface_distance - deferred_distance) > max(0.02, deferred_distance * 0.002)) {
        return vec4<f32>(0.0);
    }

    let albedo_ao = textureLoad(gbuffer_albedo, pixel, 0);
    let normal_material = textureLoad(gbuffer_normal_material, pixel, 0);

    var pbr: PBRData;
    pbr.albedo = albedo_ao.rgb;
    pbr.alpha = 1.0;
    pbr.metallic = normal_material.w;
    pbr.roughness = normal_material.z;
    pbr.occlusion = albedo_ao.a;
    pbr.emissive = vec3<f32>(0.0);
    pbr.ibl_diffuse = vec3<f32>(0.0);
    pbr.N = octahedral_decode(normal_material.xy);
    pbr.V = normalize(camera.position.xyz - surface_position);
    pbr.NdotV = clamp(dot(pbr.N, pbr.V), 0.0, 1.0);

    if (pbr.roughness >= params.roughness_fade_end || params.intensity <= 0.0) {
        return vec4<f32>(0.0);
    }

    // The exact environment specular term the deferred lighting pass added.
    // Subtracting the stored value guarantees the reflection replaces exactly
    // that light, even when a bright IBL sun or star moved between frames.
    let reflection_direction = normalize(reflect(-pbr.V, pbr.N));
    let environment_specular = textureLoad(environment_specular_texture, pixel, 0).rgb;
    pbr.brdf_lut = textureSampleLevel(
        ibl_brdf_lut_texture,
        ibl_brdf_lut_sampler,
        vec2<f32>(
            max(pbr.NdotV, 0.0001),
            clamp(pbr.roughness, 0.0001, 1.0),
        ),
        0.0,
    ).rg;

    // Planar reflections. Surfaces on a reflector plane use that plane's
    // offscreen mirrored layer, whose coverage does not end at the camera
    // frustum. The roughness fade below keeps matte surfaces on their
    // image-based lighting.
    for (var plane_index: u32 = 0u; plane_index < params.planar_count; plane_index = plane_index + 1u) {
        let plane = params.planar_planes[plane_index];
        if (plane.w <= 0.5) {
            continue;
        }
        let normal_data = params.planar_normals[plane_index];
        let plane_normal = normalize(normal_data.xyz);
        let plane_offset = surface_position - plane.xyz;
        let plane_distance = abs(dot(plane_offset, plane_normal));
        let faces_plane = dot(pbr.N, plane_normal) > 0.5;
        if (plane_distance <= max(normal_data.w, 0.001) && faces_plane) {
            let planar_roughness_fade = 1.0 - smoothstep(
                params.roughness_fade_start,
                params.roughness_fade_end,
                pbr.roughness,
            );
            let planar_weight = clamp(
                planar_roughness_fade * params.intensity,
                0.0,
                1.0,
            );
            if (planar_weight > 0.0) {
                pbr.ibl_specular = load_planar(pixel, plane_index);
                if (params.planar_glare_enabled > 0u) {
                    pbr.ibl_specular = pbr.ibl_specular + sample_planar_glare(pixel, plane_index);
                }
                let reflected_specular = calculate_specular_ibl(pbr);
                // Deferred lighting already removed `planar_weight` of the IBL
                // specular from the scene color, so add the planar radiance
                // directly. Keep the global ambient scale on dielectric
                // reflectors so full-intensity mirrored objects do not
                // overpower the floor diffuse and tint its shadows; metallic
                // mirrors show full scene radiance.
                let planar_ambient = mix(
                    AMBIENT_INTENSITY,
                    1.0,
                    clamp(pbr.metallic, 0.0, 1.0),
                );
                let planar_delta = reflected_specular * pbr.occlusion
                    * planar_ambient * planar_weight;
                return vec4<f32>(planar_delta, planar_weight);
            }
            return vec4<f32>(0.0);
        }
    }

    let approaching_viewer = dot(reflection_direction, pbr.V) > 0.0;
    let view_depth = linearize_depth(depth);
    var position = surface_position + pbr.N * max(0.02, view_depth * 0.002);
    var previous = position;
    var previous_sample = trace_point(position);
    var traveled = 0.0;
    var step_length = clamp(view_depth * 0.02, 0.05, 1.0);
    var hit: RaySample;
    var crossing_hit = false;
    var sky_hit = false;
    var last_sky_uv = vec2<f32>(0.0);
    var has_sky = false;

    for (var step: u32 = 0u; step < params.max_steps; step = step + 1u) {
        previous = position;
        position = position + reflection_direction * step_length;
        traveled = traveled + step_length;
        if (traveled >= params.max_distance) {
            break;
        }

        let ray = trace_point(position);
        let previous_in_front = previous_sample.valid
            && (previous_sample.sky
                || previous_sample.ray_depth <= previous_sample.surface_depth + 1.0e-4);
        previous_sample = ray;
        if (!ray.valid) {
            break;
        }
        if (ray.sky) {
            // Remember the last sky sample. If the march finds no geometry we
            // use the rendered skybox instead of the environment cube's mips,
            // but a later geometry hit always wins.
            last_sky_uv = ray.uv;
            has_sky = true;
            step_length = step_length * 1.06;
            continue;
        }
        if (ray.hit && (previous_in_front || approaching_viewer)) {
            // A ray moving toward the camera crosses the visible front depth
            // from behind when it strikes a foreground object between the
            // reflector and the viewer (for example a mirror sphere reflecting
            // the player capsule). The thickness bound already keeps
            // background depth discontinuities from counting as hits.
            hit = ray;
            break;
        }
        if (ray.ray_depth > ray.surface_depth && previous_in_front) {
            // The ray crossed behind a surface between the previous and this
            // sample. Bisect the crossing so a coarse step cannot miss a hit.
            // Only a sample that actually entered the surface shell counts;
            // a jump across a depth discontinuity (such as the silhouette of
            // a foreground object) must not be treated as a hit.
            var crossing_low = previous;
            var crossing_high = position;
            for (var refine: u32 = 0u; refine < params.refine_steps; refine = refine + 1u) {
                let middle = (crossing_low + crossing_high) * 0.5;
                let probe = trace_point(middle);
                let probe_behind = probe.valid
                    && !probe.sky
                    && probe.ray_depth > probe.surface_depth;
                if (probe_behind) {
                    crossing_high = middle;
                } else {
                    crossing_low = middle;
                }
            }
            let crossing = trace_point(crossing_high);
            if (crossing.valid && !crossing.sky && crossing.hit) {
                hit = crossing;
                hit.hit = true;
                crossing_hit = true;
                break;
            }
            // The crossing ended on the sky, behind the camera, or past the
            // surface thickness; keep marching instead of treating the
            // surface as an occluder.
        }

        step_length = step_length * 1.06;
    }

    if (!hit.hit && has_sky) {
        hit.valid = true;
        hit.hit = true;
        hit.uv = last_sky_uv;
        hit.ray_depth = params.far;
        sky_hit = true;
    }
    let roughness_fade = 1.0 - smoothstep(
        params.roughness_fade_start,
        params.roughness_fade_end,
        pbr.roughness,
    );
    if (!hit.hit) {
        // The ray left the screen or pointed behind the camera. Sample the
        // scene reflection probe so off-screen rooms, transparency, and
        // reflected objects replace the sky-only environment fallback.
        let weight = clamp(roughness_fade * params.intensity, 0.0, 1.0);
        if (weight <= 0.0) {
            return vec4<f32>(0.0);
        }
        pbr.ibl_specular = sample_reflection_probe(reflection_direction);
        let reflected_specular = calculate_specular_ibl(pbr);
        // The probe is already lit scene radiance; environment_specular is the
        // ambient-scaled sky term it replaces.
        var delta = (
            reflected_specular * pbr.occlusion
                - environment_specular
        ) * weight;
        let own_color = load_scene_color(pixel).rgb;
        delta = max(delta, -own_color);
        // Keep the debug coverage channel SSR-only; the probe fallback does not
        // count as a screen-space hit.
        return vec4<f32>(delta, 0.0);
    }

    var hit_uv = hit.uv;
    if (!crossing_hit && !sky_hit) {
        // Refine a direct hit between the last outside sample and the first
        // inside one.
        var low = previous;
        var high = position;
        for (var refine: u32 = 0u; refine < params.refine_steps; refine = refine + 1u) {
            let middle = (low + high) * 0.5;
            let ray = trace_point(middle);
            if (ray.hit) {
                high = middle;
            } else {
                low = middle;
            }
        }
        let refined = trace_point(high);
        if (refined.valid) {
            hit_uv = refined.uv;
        }
    }

    let distance_fade = select(
        1.0 - smoothstep(
            params.max_distance * 0.75,
            params.max_distance,
            hit.ray_depth,
        ),
        1.0,
        sky_hit,
    );
    // No screen-fixed border mask: the coverage ends at the real hit boundary.
    // The screen edge itself is the only boundary the trace cannot cross.
    let weight = clamp(distance_fade * roughness_fade * params.intensity, 0.0, 1.0);
    if (weight <= 0.0) {
        return vec4<f32>(0.0);
    }

    pbr.ibl_specular = sample_scene_color(hit_uv);
    if (params.glare_enabled > 0u) {
        // Light glare is post-lighting additive radiance, so it is not part of
        // scene color; sample it at the hit pixel so mirrors reflect the glow.
        pbr.ibl_specular = pbr.ibl_specular + sample_glare(hit_uv);
    }
    let reflected_specular = calculate_specular_ibl(pbr);
    // Scene color is already fully lit, so the replacement radiance is not
    // scaled by AMBIENT_INTENSITY again; only the stored environment term is.
    var delta = (
        reflected_specular * pbr.occlusion
            - environment_specular
    ) * weight;

    // Never subtract more light than the pixel already has.
    let own_color = load_scene_color(pixel).rgb;
    delta = max(delta, -own_color);

    return vec4<f32>(delta, weight);
}
