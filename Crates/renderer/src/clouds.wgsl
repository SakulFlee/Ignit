// Raymarched volumetric cloud pass.
//
// Each pixel reconstructs its view ray from the unjittered inverse
// view-projection, intersects the cloud slab [altitude, altitude + thickness],
// and integrates density front-to-back up to the scene depth. Lighting uses a
// short secondary march toward the sun for self-shadowing, a Henyey-Greenstein
// phase term, and the sky palette for ambient fill. The pass also writes a
// cloud-shadow factor for scene geometry, plus a depth history mirror so the
// next frame can reject reprojected samples from disoccluded surfaces.

const PI: f32 = 3.14159265359;
const CLOUD_FAR: f32 = 120000.0;
// Extinction per metre at unit density. With the default 620 m slab a dense
// core reaches an optical depth of a few units, enough for opaque clouds.
const EXTINCTION: f32 = 0.0075;
const HISTORY_DEPTH_TOLERANCE: f32 = 0.05;
// The tiling height field is sampled in cloud-space, offset and scaled so its
// broad variation decorrelates from the footprint noise.
const HEIGHT_FIELD_SCALE: f32 = 0.7;
// The 512² tileable noise texture spans 16 base noise cells per axis.
const CLOUD_NOISE_TILE: f32 = 16.0;
const HEIGHT_FIELD_OFFSET: vec2<f32> = vec2<f32>(0.37, 0.61);
const MIN_LOCAL_THICKNESS: f32 = 0.35;

struct CloudParams {
    inverse_view_projection: mat4x4<f32>,
    previous_view_projection: mat4x4<f32>,
    inverse_previous_view_projection: mat4x4<f32>,
    camera_position: vec4<f32>,
    // coverage, softness, density, scale
    layer_a: vec4<f32>,
    // altitude, thickness, detail, padding
    layer_b: vec4<f32>,
    // offset.x, offset.y, drift.x, drift.y
    layer_c: vec4<f32>,
    // sun-lit colour, sun_strength
    lit_color: vec4<f32>,
    // shaded colour, padding
    shadow_color: vec4<f32>,
    // sun direction (xyz), padding
    sun_direction: vec4<f32>,
    // sun tint (rgb), exposure
    sun_color: vec4<f32>,
    day_zenith: vec4<f32>,
    day_horizon: vec4<f32>,
    night_zenith: vec4<f32>,
    night_horizon: vec4<f32>,
    // current-frame weight, history valid, shadow strength, frame index
    settings: vec4<f32>,
    // view steps, light steps, padding, padding
    steps: vec4<u32>,
    // resolution x, resolution y, padding, padding
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: CloudParams;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var history_cloud: texture_2d<f32>;
@group(0) @binding(3) var history_depth: texture_2d<f32>;
@group(0) @binding(4) var cloud_height_texture: texture_2d<f32>;
@group(0) @binding(5) var cloud_height_sampler: sampler;
@group(0) @binding(6) var cloud_noise_texture: texture_2d<f32>;
@group(0) @binding(7) var cloud_noise_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
};

struct CloudFragmentOutput {
    // Premultiplied in-scattering radiance and transmittance.
    @location(0) cloud: vec4<f32>,
    // Scene depth mirror for next-frame disocclusion rejection.
    @location(1) depth: f32,
    // Cloud-shadow transmittance applied to scene geometry.
    @location(2) shadow: f32,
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

fn cloud_hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

/// Four-octave fBm evaluated from the precomputed two-band noise texture.
///
/// `octaves == 4` combines the normalized low (two-octave) and high (two
/// higher-octave) bands using the layer's `detail` weight, matching the
/// original procedural fBm's weighted average with one texture fetch. Lighter
/// light/shadow samples pass `octaves == 2` and read only the low band.
fn cloud_fbm(p: vec2<f32>, detail: f32, octaves: u32) -> f32 {
    let noise = textureSampleLevel(
        cloud_noise_texture,
        cloud_noise_sampler,
        p / CLOUD_NOISE_TILE,
        0.0,
    );
    if (octaves >= 4u) {
        let weight = clamp(detail, 0.0, 1.0);
        return (noise.r * 0.75 + noise.g * 0.1875 * weight)
            / max(0.75 + 0.1875 * weight, 1.0e-4);
    }
    return noise.r;
}

/// Normalized density at world position `p`, in `0..=1`.
fn cloud_density(p: vec3<f32>, octaves: u32) -> f32 {
    let coverage = clamp(params.layer_a.x, 0.0, 1.0);
    if (coverage <= 0.0) {
        return 0.0;
    }
    let base_height = params.layer_b.x;
    let global_thickness = max(params.layer_b.y, 1.0);
    if (p.y <= base_height || p.y >= base_height + global_thickness) {
        return 0.0;
    }

    let scale = max(params.layer_a.w, 1.0e-6);
    let detail = clamp(params.layer_b.z, 0.0, 1.0);
    let uv = p.xz * scale + params.layer_c.xy + params.layer_c.zw;

    // A cheap tiling height field varies the local cloud top per XZ column.
    // It gives the slab a rolling silhouette without paying for 3D fBm at
    // every raymarch and light sample.
    let height_noise = clamp(
        textureSampleLevel(
            cloud_height_texture,
            cloud_height_sampler,
            uv * HEIGHT_FIELD_SCALE + HEIGHT_FIELD_OFFSET,
            0.0,
        ).r,
        0.0,
        1.0,
    );
    let local_thickness = max(
        global_thickness * mix(MIN_LOCAL_THICKNESS, 1.0, height_noise),
        1.0,
    );
    let height = (p.y - base_height) / local_thickness;
    if (height <= 0.0 || height >= 1.0) {
        return 0.0;
    }

    // Slight vertical warp breaks the flat column look without an expensive
    // 3D noise field.
    let warped = uv + vec2<f32>(
        sin(height * PI) * 0.12,
        cos(height * 2.3) * 0.08,
    );
    let shape = cloud_fbm(warped, detail, octaves);
    let threshold = 1.0 - coverage;
    let edge = max(params.layer_a.y, 1.0e-3);
    let mask = smoothstep(threshold, min(threshold + edge, 1.0), shape);

    let base_fade = smoothstep(0.0, 0.16, height);
    let top_fade = 1.0 - smoothstep(0.72, 1.0, height);
    let profile = base_fade * top_fade;
    return mask * profile * clamp(params.layer_a.z, 0.0, 1.0);
}

/// Henyey-Greenstein phase normalized so isotropic scattering equals 1.
fn cloud_phase(cos_theta: f32) -> f32 {
    let g = 0.58;
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_theta, 1.0e-3);
    let phase = (1.0 - g2) / (denom * sqrt(denom));
    return clamp(phase, 0.0, 4.0);
}

/// Distance along `direction` from `origin` through the cloud slab, clamped to
/// `t_max`. Returns `(enter, exit)`; an empty interval has `exit <= enter`.
fn cloud_slab_interval(origin: vec3<f32>, direction: vec3<f32>, t_max: f32) -> vec2<f32> {
    let base_height = params.layer_b.x;
    let top_height = base_height + max(params.layer_b.y, 1.0);
    var t_enter = 0.0;
    var t_exit = t_max;
    if (abs(direction.y) > 1.0e-5) {
        let t0 = (base_height - origin.y) / direction.y;
        let t1 = (top_height - origin.y) / direction.y;
        t_enter = max(min(t0, t1), 0.0);
        t_exit = min(max(t0, t1), t_max);
    } else if (origin.y < base_height || origin.y > top_height) {
        return vec2<f32>(1.0, 0.0);
    }
    t_exit = min(t_exit, CLOUD_FAR);
    return vec2<f32>(t_enter, t_exit);
}

/// Transmittance of the cloud column from `p` toward the sun.
fn cloud_light_transmittance(p: vec3<f32>, sun: vec3<f32>, light_steps: u32) -> f32 {
    if (light_steps == 0u) {
        return 1.0;
    }
    let base_height = params.layer_b.x;
    let top_height = base_height + max(params.layer_b.y, 1.0);
    let t_exit = (top_height - p.y) / max(sun.y, 0.08);
    if (t_exit <= 0.0) {
        return 1.0;
    }
    let step_len = t_exit / f32(light_steps);
    var optical_depth = 0.0;
    for (var i = 0u; i < light_steps; i += 1u) {
        let sample_position = p + sun * (step_len * (f32(i) + 0.5));
        optical_depth += cloud_density(sample_position, 2u) * step_len;
    }
    return exp(-optical_depth * EXTINCTION * 0.9);
}

/// Cloud-shadow transmittance for a world-space surface point.
fn cloud_shadow(world_position: vec3<f32>) -> f32 {
    let strength = clamp(params.settings.z, 0.0, 1.0);
    if (strength <= 0.001 || params.layer_a.x <= 0.0) {
        return 1.0;
    }
    let sun = normalize(params.sun_direction.xyz);
    if (sun.y <= 0.02) {
        return 1.0;
    }
    let base_height = params.layer_b.x;
    let top_height = base_height + max(params.layer_b.y, 1.0);
    if (world_position.y >= top_height) {
        return 1.0;
    }
    let t_enter = max((base_height - world_position.y) / sun.y, 0.0);
    let t_exit = (top_height - world_position.y) / sun.y;
    if (t_exit <= t_enter) {
        return 1.0;
    }
    let steps = 4u;
    let step_len = (t_exit - t_enter) / f32(steps);
    var optical_depth = 0.0;
    for (var i = 0u; i < steps; i += 1u) {
        let sample_position = world_position + sun * (t_enter + step_len * (f32(i) + 0.5));
        optical_depth += cloud_density(sample_position, 2u) * step_len;
    }
    return clamp(
        exp(-optical_depth * EXTINCTION * 1.35 * strength),
        0.0,
        1.0,
    );
}

fn clip_to_world(inverse_view_projection: mat4x4<f32>, ndc: vec2<f32>, z: f32) -> vec3<f32> {
    let clip = inverse_view_projection * vec4<f32>(ndc, z, 1.0);
    if (abs(clip.w) < 1.0e-8) {
        return vec3<f32>(0.0);
    }
    return clip.xyz / clip.w;
}

fn sample_history(coord: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let max_pixel = vec2<i32>(size) - vec2<i32>(1);
    let sample_coord = coord - vec2<f32>(0.5);
    let base = floor(sample_coord);
    let frac = sample_coord - base;
    let base_pixel = vec2<i32>(base);

    let p00 = clamp(base_pixel, vec2<i32>(0), max_pixel);
    let p10 = clamp(base_pixel + vec2<i32>(1, 0), vec2<i32>(0), max_pixel);
    let p01 = clamp(base_pixel + vec2<i32>(0, 1), vec2<i32>(0), max_pixel);
    let p11 = clamp(base_pixel + vec2<i32>(1, 1), vec2<i32>(0), max_pixel);

    let c00 = textureLoad(history_cloud, p00, 0);
    let c10 = textureLoad(history_cloud, p10, 0);
    let c01 = textureLoad(history_cloud, p01, 0);
    let c11 = textureLoad(history_cloud, p11, 0);
    return mix(mix(c00, c10, frac.x), mix(c01, c11, frac.x), frac.y);
}

fn march_clouds(
    origin: vec3<f32>,
    direction: vec3<f32>,
    t_max: f32,
    pixel: vec2<f32>,
    frame: f32,
    steps: u32,
    light_steps: u32,
) -> vec4<f32> {
    if (params.layer_a.x <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let interval = cloud_slab_interval(origin, direction, t_max);
    if (interval.y <= interval.x) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let sun = normalize(params.sun_direction.xyz);
    let sun_elevation = sun.y;
    let day = smoothstep(-0.12, 0.25, sun_elevation);
    let sun_up = clamp(sun_elevation, 0.0, 1.0);
    let exposure = params.sun_color.w;
    let zenith = mix(params.night_zenith.rgb, params.day_zenith.rgb, day);
    let horizon = mix(params.night_horizon.rgb, params.day_horizon.rgb, day);
    let ambient = (horizon * 0.55 + zenith * 0.35) * exposure * 0.75
        + params.shadow_color.rgb * exposure * 0.35;
    let direct = params.lit_color.rgb * params.sun_color.rgb * exposure
        * params.lit_color.w * (0.35 + 0.65 * sun_up) * day;
    let phase = cloud_phase(dot(direction, sun));

    let step_count = max(steps, 1u);
    let step_len = (interval.y - interval.x) / f32(step_count);
    let jitter = cloud_hash(pixel + vec2<f32>(frame * 0.6180339, frame * 0.4142135));
    var t = interval.x + step_len * jitter;
    var transmittance = 1.0;
    var radiance = vec3<f32>(0.0);

    for (var i = 0u; i < step_count; i += 1u) {
        let p = origin + direction * t;
        let density = cloud_density(p, 4u);
        if (density > 0.0005) {
            let sigma = density * EXTINCTION;
            let step_transmittance = exp(-sigma * step_len);
            let light_transmittance = cloud_light_transmittance(p, sun, light_steps);
            let colour = ambient + direct * phase * light_transmittance;
            let alpha = 1.0 - step_transmittance;
            radiance += transmittance * colour * alpha;
            transmittance *= step_transmittance;
            if (transmittance < 0.012) {
                break;
            }
        }
        t += step_len;
    }

    return vec4<f32>(radiance, clamp(transmittance, 0.0, 1.0));
}

@fragment
fn fs_main(in: VertexOutput) -> CloudFragmentOutput {
    let size = max(params.extra.xy, vec2<f32>(1.0));
    let pixel = clamp(in.position.xy, vec2<f32>(0.0), size - vec2<f32>(1.0));
    let ndc = vec2<f32>(
        (pixel.x / size.x) * 2.0 - 1.0,
        1.0 - (pixel.y / size.y) * 2.0,
    );
    let near = clip_to_world(params.inverse_view_projection, ndc, 0.0);
    let far = clip_to_world(params.inverse_view_projection, ndc, 1.0);
    let direction = normalize(far - near);
    let depth = textureLoad(scene_depth, vec2<i32>(pixel), 0);

    var t_max = CLOUD_FAR;
    var shadow = 1.0;
    if (depth < 0.999999) {
        let surface = clip_to_world(params.inverse_view_projection, ndc, depth);
        t_max = max(distance(surface, near), 0.0);
        shadow = cloud_shadow(surface);
    }

    let frame = params.settings.w;
    var result = march_clouds(
        near,
        direction,
        t_max,
        pixel,
        frame,
        params.steps.x,
        params.steps.y,
    );

    let current_weight = clamp(params.settings.x, 0.0, 1.0);
    if (params.settings.y > 0.5 && current_weight < 0.999) {
        let surface_world = clip_to_world(params.inverse_view_projection, ndc, depth);
        let previous_clip = params.previous_view_projection * vec4<f32>(surface_world, 1.0);
        if (previous_clip.w > 1.0e-5) {
            let previous_ndc = previous_clip.xyz / previous_clip.w;
            if (
                all(previous_ndc.xy >= vec2<f32>(-1.0))
                && all(previous_ndc.xy <= vec2<f32>(1.0))
                && previous_ndc.z >= 0.0
                && previous_ndc.z <= 1.0
            ) {
                let previous_pixel_f = vec2<f32>(
                    (previous_ndc.x * 0.5 + 0.5) * size.x,
                    (0.5 - previous_ndc.y * 0.5) * size.y,
                );
                let max_pixel = vec2<i32>(size) - vec2<i32>(1);
                let previous_pixel = clamp(
                    vec2<i32>(floor(previous_pixel_f)),
                    vec2<i32>(0),
                    max_pixel,
                );
                let previous_depth = textureLoad(history_depth, previous_pixel, 0).r;
                let previous_ndc_cont = vec2<f32>(
                    (previous_pixel_f.x / size.x) * 2.0 - 1.0,
                    1.0 - (previous_pixel_f.y / size.y) * 2.0,
                );
                let previous_world = clip_to_world(
                    params.inverse_previous_view_projection,
                    previous_ndc_cont,
                    previous_depth,
                );
                let current_distance = max(distance(surface_world, near), 1.0);
                let tolerance = max(current_distance * HISTORY_DEPTH_TOLERANCE, 1.0e-3);
                if (distance(surface_world, previous_world) <= tolerance) {
                    let history = sample_history(previous_pixel_f, size);
                    result = mix(history, result, current_weight);
                }
            }
        }
    }

    var out: CloudFragmentOutput;
    out.cloud = result;
    out.depth = depth;
    out.shadow = shadow;
    return out;
}
