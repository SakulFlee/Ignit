//! Deterministically generates the marble floor textures used by the
//! all-in-one gallery.
//!
//! Run from the workspace root:
//!
//! ```text
//! cargo run -p template_all_in_one --example generate_marble
//! cargo run -p template_all_in_one --example generate_marble -- --check
//! ```
//!
//! `--check` regenerates the pixels in memory and compares them with the
//! committed PNGs. It allows a one-step 8-bit difference per channel so the
//! check stays stable across platforms whose `sin`/`powf` implementations
//! round differently.

use std::f32::consts::TAU;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

const WIDTH: u32 = 2048;
const HEIGHT: u32 = 1024;
const ALBEDO: &str = "marble_albedo.png";
const ROUGHNESS: &str = "marble_roughness.png";

fn main() {
    let check = std::env::args().any(|arg| arg == "--check");
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("Assets/Textures");

    if check {
        run_check(&directory);
    } else {
        run_generation(&directory);
    }
}

fn run_generation(directory: &Path) {
    std::fs::create_dir_all(directory).expect("create texture directory");
    let (albedo, roughness) = generate();

    write_rgba(&directory.join(ALBEDO), WIDTH, HEIGHT, &albedo);
    write_rgba(&directory.join(ROUGHNESS), WIDTH, HEIGHT, &roughness);
    println!(
        "wrote {} and {}",
        directory.join(ALBEDO).display(),
        directory.join(ROUGHNESS).display()
    );
}

fn run_check(directory: &Path) {
    let (albedo, roughness) = generate();
    let mut failed = false;

    for (name, expected) in [(ALBEDO, &albedo), (ROUGHNESS, &roughness)] {
        let path = directory.join(name);
        match read_rgba(&path) {
            Ok((width, height, actual)) => {
                if width != WIDTH || height != HEIGHT {
                    eprintln!("{name}: expected {WIDTH}x{HEIGHT}, found {width}x{height}");
                    failed = true;
                    continue;
                }

                let mut mismatched = 0usize;
                let mut max_difference = 0i32;
                for (index, (&expected, &actual)) in expected.iter().zip(actual.iter()).enumerate()
                {
                    let difference = (i32::from(expected) - i32::from(actual)).abs();
                    if difference > 1 {
                        mismatched += 1;
                        max_difference = max_difference.max(difference);
                        if mismatched <= 5 {
                            eprintln!("{name}: pixel byte {index} differs by {difference}");
                        }
                    }
                }

                if mismatched > 0 {
                    eprintln!(
                        "{name}: {mismatched} bytes differ (max {max_difference}); \
                         regenerate with `cargo run -p template_all_in_one \
                         --example generate_marble`"
                    );
                    failed = true;
                } else {
                    println!("{name}: up to date");
                }
            }
            Err(error) => {
                eprintln!("{name}: {error}");
                failed = true;
            }
        }
    }

    if failed {
        std::process::exit(1);
    }
}

fn write_rgba(path: &Path, width: u32, height: u32, pixels: &[u8]) {
    let file = File::create(path).expect("create texture file");
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("write png header");
    writer
        .write_image_data(pixels)
        .expect("write png image data");
}

fn read_rgba(path: &Path) -> Result<(u32, u32, Vec<u8>), Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().expect("png output size")];
    let info = reader.next_frame(&mut buffer)?;
    buffer.truncate(info.buffer_size());
    Ok((info.width, info.height, buffer))
}

/// Generates the albedo and roughness pixel buffers.
fn generate() -> (Vec<u8>, Vec<u8>) {
    let mut albedo = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    let mut roughness = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);

    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let u = x as f32 / WIDTH as f32;
            let v = y as f32 / HEIGHT as f32;

            // Keep the pattern roughly square in world space; the floor mesh
            // is twice as wide as it is deep.
            let p = [u * 2.0, v];

            // Domain-warped flow fields at three distinct angles. Layered
            // sheets read as marble; combining them with `max` keeps the
            // crossings from stacking into dark bands.
            let warp0 = fbm(p[0] * 2.6 + 11.7, p[1] * 2.6 + 4.3, 5) - 0.5;
            let warp1 = fbm(p[0] * 2.6 + 27.1, p[1] * 2.6 + 19.9, 5) - 0.5;
            let warp2 = fbm(p[0] * 3.7 + 3.7, p[1] * 3.7 + 15.2, 4) - 0.5;

            let flow_a = p[0] * 4.6 + p[1] * 1.5 + warp0 * 3.0 + warp1 * 1.2;
            let flow_b = p[0] * 1.6 - p[1] * 4.4 + warp1 * 2.6 - warp0 * 1.0;
            let flow_c = p[0] * 3.4 + p[1] * 3.8 + warp2 * 2.0;

            let primary = vein(flow_a, 0.75);
            let secondary = vein(flow_b * 1.2 + 1.7, 0.85);
            let tertiary = vein(flow_c * 1.8 + 3.1, 0.95);
            let vein_amount = primary.max(secondary * 0.55).max(tertiary * 0.28);

            // A separate sparse family of warm streaks. The mask keeps them
            // clustered instead of covering the whole floor.
            let flow_d = p[0] * 2.9 - p[1] * 2.2 + warp0 * 2.4 + warp2 * 1.6;
            let brown_streak =
                vein(flow_d * 1.1 + 2.3, 0.8) * smoothstep(-0.1, 0.4, warp1 * 0.9 + warp2 * 0.7);

            // Mostly white stone with a slightly stronger warm/cool drift.
            let mut color = [0.92, 0.91, 0.89];
            let beige = fbm(p[0] * 1.4 + 7.0, p[1] * 1.4 + 2.0, 3) - 0.5;
            color[0] += warp0 * 0.022 + beige * 0.018;
            color[1] += warp1 * 0.016 + beige * 0.012;
            color[2] += warp2 * 0.012 + beige * 0.006;

            // Cool grey base veins.
            let grey = [0.56, 0.57, 0.61];
            let grey_weight = (vein_amount * 0.30).clamp(0.0, 0.30);
            for channel in 0..3 {
                color[channel] = color[channel] * (1.0 - grey_weight) + grey[channel] * grey_weight;
            }

            // Darker ochre/brown streaks layered on top in the masked regions.
            let brown = [0.47, 0.35, 0.20];
            let brown_weight = (brown_streak * 0.38).clamp(0.0, 0.38);
            for channel in 0..3 {
                color[channel] =
                    color[channel] * (1.0 - brown_weight) + brown[channel] * brown_weight;
            }

            // A tiny high-frequency grain keeps close-ups from looking
            // perfectly smooth without adding visible noise.
            let grain = (hash01(x as i32, y as i32, 0x9e37_79b9) - 0.5) * 0.004;
            for channel in &mut color {
                *channel = (*channel + grain).clamp(0.0, 1.0);
            }

            albedo.extend_from_slice(&[encode(color[0]), encode(color[1]), encode(color[2]), 255]);

            // Self-polished base with slightly rougher veins and streaks, so
            // the reflected ripples stay subtle.
            let polished = 0.02;
            let vein_roughness = 0.032;
            let value =
                polished + (vein_roughness - polished) * (vein_amount * 0.5 + brown_streak * 0.5);
            roughness.extend_from_slice(&[encode(value), encode(value), encode(value), 255]);
        }
    }

    (albedo, roughness)
}

fn encode(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `sin`-based marble sheet, sharpened so the veins stay thin.
fn vein(value: f32, sharpness: f32) -> f32 {
    let sheet = (value * TAU).sin().abs();
    (1.0 - sheet).powf(sharpness * 8.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Four-octave value noise in `[0, 1]`.
fn fbm(x: f32, y: f32, octaves: u32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    let mut total = 0.0;

    for octave in 0..octaves {
        sum += value_noise(x * frequency, y * frequency, octave) * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        frequency *= 2.03;
    }

    sum / total
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = smooth(x - x.floor());
    let fy = smooth(y - y.floor());

    let a = hash01(x0, y0, seed);
    let b = hash01(x0 + 1, y0, seed);
    let c = hash01(x0, y0 + 1, seed);
    let d = hash01(x0 + 1, y0 + 1, seed);

    let top = a + (b - a) * fx;
    let bottom = c + (d - c) * fx;
    top + (bottom - top) * fy
}

fn smooth(value: f32) -> f32 {
    value * value * (3.0 - 2.0 * value)
}

fn hash01(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd8163841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}
