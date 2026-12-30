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

    // Rows 11-15: reserved padding (kept for the 256-byte layout).
    _pad3: vec4<f32>,
    _pad4: vec4<f32>,
    _pad5: vec4<f32>,
    _pad6: vec4<f32>,
    _pad7: vec4<f32>,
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
