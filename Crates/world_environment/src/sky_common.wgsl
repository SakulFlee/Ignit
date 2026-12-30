// Shared analytic time-of-day sky — the colour of a given world-space
// direction `D`.  Used by both the direct-to-cube sky generator and the
// analytic diffuse generator, so the skybox and the irradiance stay in sync.
//
// Parameters are uploaded via a uniform buffer matching the layout below.
// Total struct size: 16 rows × 16 bytes = 256 bytes.
//
// Must stay in sync with `GeneratedSkyParameters` / `make_sky_parameters_buffer`.

const PI: f32 = 3.14159265359;
const TWO_PI: f32 = 6.28318530718;

// ---------------------------------------------------------------------------
// Uniform buffer — every row is 16 bytes (std140 alignment).
// ---------------------------------------------------------------------------
struct SkyParams {
    // Row 0 (offset  0): sun_direction (vec3) + 4 bytes pad
    sun_direction: vec3<f32>,
    _pad0: f32,

    // Row 1 (offset 16): 4 × f32
    sun_angular_radius: f32,
    sun_intensity: f32,
    moon_angular_radius: f32,
    moon_intensity: f32,

    // Row 2 (offset 32): 4 × f32
    star_intensity: f32,
    star_density: f32,
    exposure: f32,
    /// 1 = dynamic generated sky (specular cube holds only the static star
    /// field; the gradient and sun/moon are evaluated analytically).
    /// 0 = full environment cubemap.
    environment_mode: f32,

    // Row 3 (offset 48): ground_albedo (vec3) + 4 bytes pad
    ground_albedo: vec3<f32>,
    _pad2: f32,

    // Rows 4-10 (offset 64..): palette (7 × vec3 + pad each)
    day_zenith: vec3<f32>,
    day_horizon: vec3<f32>,
    night_zenith: vec3<f32>,
    night_horizon: vec3<f32>,
    twilight: vec3<f32>,
    sun_color: vec3<f32>,
    moon_color: vec3<f32>,

    // Rows 11-14 (offset 176..): analytic cloud deck. Keep in sync with
    // `CloudLayerParameters` and `WorldEnvironment::make_sky_parameters_data`.
    cloud_a: vec4<f32>,      // coverage, softness, density, scale
    cloud_b: vec4<f32>,      // altitude, offset x, offset y, detail
    cloud_lit: vec3<f32>,    // sun-lit colour
    cloud_sun: f32,          // direct sun strength
    cloud_shadow: vec3<f32>, // shaded colour
    _pad3: f32,
    // Row 15 (offset 240): accumulated cloud drift in noise cells; `zw` pad.
    cloud_motion: vec4<f32>,
}

// ---------------------------------------------------------------------------
// Deterministic 3D integer hash (simple integer-noise), used for the stars.
// ---------------------------------------------------------------------------
fn star_hash(cx: u32, cy: u32, cz: u32) -> u32 {
    var h = cx * 374761393u + cy * 668265263u + cz * 1274126177u;
    h = (h ^ (h >> 13u)) * 1103515245u;
    h = h ^ (h >> 16u);
    return h;
}

// ---------------------------------------------------------------------------
// Star field.
// ---------------------------------------------------------------------------

/// Raw star colour in `[0, 1]` for a world-space direction.
///
/// The field is a deterministic 3D hash grid. `star_density` selects the
/// fraction of cells that contain a star. This must stay in sync with
/// `star_color_smooth` in `shader_engine`'s `sky_color.wgsl`, which the
/// analytic skybox uses, so the generated star map and the direct sky show the
/// same stars.
fn star_color(D: vec3<f32>, star_density: f32) -> vec3<f32> {
    let threshold = 1.0 - clamp(star_density, 0.0, 1.0);
    if (threshold >= 1.0) {
        return vec3<f32>(0.0);
    }

    const STAR_GRID: f32 = 90.0;
    let bias = i32(STAR_GRID);
    let base = vec3<i32>(floor(D * STAR_GRID)) + vec3<i32>(bias);
    let star_colour = vec3<f32>(0.85, 0.9, 1.0);
    var result = vec3<f32>(0.0);

    // Sum the 3×3×3 neighbourhood so a star is not clipped at its hash-cell
    // boundary and stars in adjacent cells are visible. This is what makes the
    // analytic sky's star density; the star map must use the same function or
    // it looks far sparser.
    for (var dz: i32 = -1; dz <= 1; dz = dz + 1) {
        for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
            for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
                let cell = base + vec3<i32>(dx, dy, dz);
                let h = star_hash(u32(cell.x), u32(cell.y), u32(cell.z));
                let bright = f32(h & 0xFFFFu) / 65535.0;
                if (bright > threshold) {
                    let off = star_hash(
                        u32(cell.x) + 0x9E3779B9u,
                        u32(cell.y) + 0x85EBCA6Bu,
                        u32(cell.z) + 0xC2B2AE35u,
                    );
                    let ox = f32(off & 0xFFu) / 255.0 - 0.5;
                    let oy = f32((off >> 8u) & 0xFFu) / 255.0 - 0.5;
                    let oz = f32((off >> 16u) & 0xFFu) / 255.0 - 0.5;
                    let centre = (vec3<f32>(cell) - vec3<f32>(f32(bias)))
                        + vec3<f32>(ox, oy, oz);
                    let dist = length(D * STAR_GRID - centre);

                    // A tight core with a faint, narrow halo. The halo keeps
                    // faint stars visible without the soft wide glow that a
                    // flat `exp(-dist²·80)` profile produced.
                    let core = exp(-dist * dist * 260.0)
                        + 0.10 * exp(-dist * dist * 60.0);
                    let brightness = (bright - threshold) / (1.0 - threshold) * core;
                    result += star_colour * brightness;
                }
            }
        }
    }

    return result;
}

// ---------------------------------------------------------------------------
// Sky colour for a world-space direction `D`.
// ---------------------------------------------------------------------------
fn sky_color(
    D: vec3<f32>,
    sun_dir: vec3<f32>,
    sun_angular_radius: f32,
    sun_intensity: f32,
    moon_angular_radius: f32,
    moon_intensity: f32,
    star_intensity: f32,
    star_density: f32,
    exposure: f32,
    ground_albedo: vec3<f32>,
    day_zenith: vec3<f32>,
    day_horizon: vec3<f32>,
    night_zenith: vec3<f32>,
    night_horizon: vec3<f32>,
    twilight: vec3<f32>,
    sun_color: vec3<f32>,
    moon_color: vec3<f32>,
) -> vec3<f32> {
    // By-value `SkyParams` struct args are miscompiled on some Adreno Vulkan
    // drivers (read as ~0), so this function takes each field individually.
    let sun_elev = sun_dir.y; // in [-1, 1]

    let day_factor = smoothstep(-0.1, 0.25, sun_elev);
    let night_factor = 1.0 - day_factor;
    let ground_fade = smoothstep(-0.02, 0.02, D.y);
    let ground_tint = mix(0.03, 1.0, day_factor);

    // Fully below the horizon the sky is only the flat ground tint; skip the
    // expensive sun/moon and star evaluation for those pixels.
    if (D.y <= -0.02) {
        return ground_albedo * ground_tint * exposure;
    }

    // --- Day / night sky gradient -----------------------------------------
    let zenith = mix(night_zenith, day_zenith, day_factor);
    let horizon = mix(night_horizon, day_horizon, day_factor);

    // Per-pixel vertical fade between horizon and zenith. The low exponent
    // makes the saturated zenith blue dominate most of the sky, keeping the
    // pale horizon to a thin band at the bottom.
    let height = clamp(D.y, 0.0, 1.0);
    var colour = mix(horizon, zenith, pow(height, 0.3));

    // --- Twilight warm band -----------------------------------------------
    // Peaks when the sun sits on the horizon and hugs the horizon line.
    // The falloff is widened so the glow persists over a broader sunset band,
    // but `twilight_visible` gates it off entirely once the sun is well below
    // the horizon, keeping the night sky clean.
    let twilight_ish = exp(-abs(sun_elev) * 5.0);
    let twilight_visible = smoothstep(-0.15, 0.0, sun_elev);
    let horizon_term = pow(1.0 - height, 2.0);
    colour += twilight * twilight_ish * horizon_term * twilight_visible;

    // --- Sun disk + halo --------------------------------------------------
    let cos_a = clamp(dot(D, sun_dir), -1.0, 1.0);
    let sun_ang = acos(cos_a);
    let sun_visible = smoothstep(-0.05, 0.05, sun_elev);

    // Soft Gaussian core: a smooth falloff from a bright centre so the sun
    // reads as a gradient instead of a flat-topped dot.
    let core_sigma = sun_angular_radius;
    let disk = exp(-0.5 * sun_ang * sun_ang / (core_sigma * core_sigma));
    colour += sun_color * sun_intensity * disk * sun_visible;

    // Compact halo, sized relative to the sun so it stays a tight glow.
    let halo_sigma = sun_angular_radius * 2.5;
    let halo = exp(-0.5 * sun_ang * sun_ang / (halo_sigma * halo_sigma));
    colour += twilight * sun_intensity * 0.1 * halo * sun_visible;

    // --- Moon (opposite the sun, visible at night) -------------------------
    let moon_dir = -sun_dir;
    let moon_ang = acos(clamp(dot(D, moon_dir), -1.0, 1.0));
    // Note: `edge0 < edge1` is required for `smoothstep` (the reverse would be
    // undefined behaviour in WGSL), so night = `1.0 - day` instead.
    let moon_visible = 1.0 - smoothstep(-0.05, 0.05, sun_elev); // night only

    // Super-Gaussian disk (^8): a uniformly lit moon with a tight soft edge.
    // Lower powers leave a flat bright "dot" in the centre and spread the
    // falloff far past the disk, making the moon look bigger than it is.
    let moon_sigma = moon_angular_radius;
    let moon_disk = exp(-pow(moon_ang / moon_sigma, 8.0));
    colour += moon_color * moon_intensity * moon_disk * moon_visible;

    // Compact halo, sized relative to the moon like the sun's — kept faint so
    // it reads as a subtle earthshine glow rather than a big soft field.
    let moon_halo_sigma = moon_sigma * 1.5;
    let moon_halo = exp(-moon_ang * moon_ang / (2.0 * moon_halo_sigma * moon_halo_sigma));
    colour += moon_color * moon_intensity * 0.1 * moon_halo * moon_visible;

    // --- Stars (deterministic, faded in at night) --------------------------
    if (star_intensity > 0.0 && night_factor > 0.0 && star_density > 0.0) {
        colour += star_color(D, star_density) * star_intensity * night_factor * 0.8;
    }

    // --- Ground (below the horizon) ----------------------------------------
    // The ground is a flat albedo tint that fades into the sky across the
    // horizon. At night it is dimmed hard so the lower half of the sky reads
    // as near-black instead of a bright grey band (daytime is unchanged).
    colour = mix(ground_albedo * ground_tint, colour, ground_fade);

    // --- Exposure ----------------------------------------------------------
    colour *= exposure;

    return colour;
}

// Analytic cloud deck
// ---------------------------------------------------------------------------
//
// A plane-projected 2-D fBm deck at `SkyParams::cloud_b.x` metres. The
// projection is two-sided, so the same deck is visible from below and from
// above it. Lighting is a cheap self-shadow approximation: the density is
// compared with a sample shifted toward the sun. This is the low-cost tier;
// a raymarched volume is a separate renderer pass.

fn cloud_hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn cloud_value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let a = cloud_hash(cell);
    let b = cloud_hash(cell + vec2<f32>(1.0, 0.0));
    let c = cloud_hash(cell + vec2<f32>(0.0, 1.0));
    let d = cloud_hash(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn cloud_fbm(p: vec2<f32>, detail: f32) -> f32 {
    var value = 0.0;
    var amplitude = 0.5;
    var frequency = 1.0;
    var total = 0.0;
    for (var octave = 0u; octave < 4u; octave++) {
        var weight = 1.0;
        if (octave >= 2u) {
            weight = clamp(detail, 0.0, 1.0);
        }
        value += cloud_value_noise(p * frequency) * amplitude * weight;
        total += amplitude * weight;
        frequency *= 2.03;
        amplitude *= 0.5;
    }
    return value / max(total, 1.0e-4);
}

/// Distance along `D` from `camera_y` to the deck at `altitude`. Negative when
/// the deck is behind the ray.
fn cloud_plane_distance(D: vec3<f32>, camera_y: f32, altitude: f32) -> f32 {
    let denom = D.y;
    if (abs(denom) < 1.0e-4) {
        return -1.0;
    }
    return (altitude - camera_y) / denom;
}

/// Cloud radiance (`rgb`) and coverage (`a`) for one sky direction.
///
/// Individual arguments, not a struct: the same Adreno Vulkan driver bug that
/// affects `sky_color` also affects large struct-by-value arguments.
fn cloud_layer(
    D: vec3<f32>,
    camera_position: vec3<f32>,
    exposure: f32,
    coverage: f32,
    softness: f32,
    density: f32,
    scale: f32,
    altitude: f32,
    offset: vec2<f32>,
    cloud_motion: vec4<f32>,
    detail: f32,
    lit_color: vec3<f32>,
    shadow_color: vec3<f32>,
    sun_strength: f32,
    sun_direction: vec3<f32>,
    sun_color: vec3<f32>,
    sky: vec3<f32>,
) -> vec4<f32> {
    if (coverage <= 0.0) {
        return vec4<f32>(0.0);
    }

    let distance = cloud_plane_distance(D, camera_position.y, altitude);
    if (distance <= 0.0) {
        return vec4<f32>(0.0);
    }

    // Bound the projected distance: a grazing ray would otherwise stretch the
    // noise into an aliased band along the horizon.
    const CLOUD_FAR: f32 = 120000.0;
    let travel = min(distance, CLOUD_FAR);
    let uv = (camera_position.xz + D.xz * travel) * scale + offset + cloud_motion.xy;

    // Far clouds lose their high-frequency detail before the deck reaches the
    // horizon, which hides the compression of a plane projection.
    let detail_fade = 1.0 - smoothstep(CLOUD_FAR * 0.15, CLOUD_FAR * 0.55, distance);
    let local_detail = clamp(detail, 0.0, 1.0) * detail_fade;

    let base = cloud_fbm(uv, local_detail);
    let threshold = 1.0 - clamp(coverage, 0.0, 1.0);
    let edge = max(softness, 1.0e-3);
    var mask = smoothstep(threshold, min(threshold + edge, 1.0), base);

    // Fade into the horizon and while the camera crosses the deck, so the
    // projection never flips across a single hard pixel.
    let horizon = 1.0 - smoothstep(CLOUD_FAR * 0.55, CLOUD_FAR, distance);
    let crossing = smoothstep(4.0, 80.0, abs(camera_position.y - altitude));
    mask *= horizon * crossing;
    if (mask <= 0.0) {
        return vec4<f32>(0.0);
    }

    // Self-shadow: compare the density with a sample shifted toward the sun.
    let sun_xz = sun_direction.xz;
    let sun_length = length(sun_xz);
    var sun_step = vec2<f32>(0.0);
    if (sun_length > 1.0e-4) {
        sun_step = sun_xz / sun_length;
    }
    let toward_sun = cloud_fbm(uv + sun_step * 0.35, local_detail);
    let shading = clamp(0.5 + (base - toward_sun) * 2.5, 0.0, 1.0);

    let day = smoothstep(-0.12, 0.25, sun_direction.y);
    let sun_up = clamp(sun_direction.y, 0.0, 1.0);
    let ambient = sky * 0.55 + shadow_color * exposure * 0.45;
    let direct = lit_color * sun_color * exposure * sun_strength
        * (0.35 + 0.65 * sun_up) * day;
    let colour = ambient + direct * shading;

    let alpha = clamp(mask * clamp(density, 0.0, 1.0), 0.0, 1.0);
    return vec4<f32>(colour, alpha);
}

/// Approximate irradiance contribution of the deck for the analytic diffuse
/// pass. Integrating `cloud_layer` into the quadrature would multiply the
/// per-texel cost by the sample count, so the deck is folded in afterwards:
/// it hides part of the sky dome and replaces it with its own flatter
/// radiance.
fn cloud_irradiance(
    irradiance: vec3<f32>,
    sun_direction: vec3<f32>,
    exposure: f32,
    coverage: f32,
    density: f32,
    lit_color: vec3<f32>,
    shadow_color: vec3<f32>,
    sun_strength: f32,
) -> vec3<f32> {
    if (coverage <= 0.0) {
        return irradiance;
    }
    let day = smoothstep(-0.12, 0.25, sun_direction.y);
    let sun_up = clamp(sun_direction.y, 0.0, 1.0);
    let radiance = shadow_color * exposure * 0.9
        + lit_color * exposure * sun_strength
            * (0.35 + 0.65 * sun_up) * day * 1.1;
    let weight = clamp(coverage, 0.0, 1.0) * clamp(density, 0.0, 1.0);
    return mix(irradiance, radiance * 3.14159265, weight * 0.6);
}
